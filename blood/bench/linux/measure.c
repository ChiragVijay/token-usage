// Measures a program from outside, the same way for any program.
// cc -O2 measure.c -lX11 -lXdamage -lXtst -o measure
// ./measure run TIMES PROGRAM [ARGS]: time and memory of a command.
// ./measure window TITLE IDLE_SECONDS PROGRAM [ARGS]: how long until a window is on the screen and
// has drawn, how long a key takes to change it, and the processor time and memory it uses.
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/extensions/XTest.h>
#include <X11/extensions/Xdamage.h>
#include <X11/keysym.h>
#include <poll.h>
#include <signal.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define KEYS 60
static Display *d;
static int damage_event;
static pid_t child;
static double ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e3 + t.tv_nsec / 1e6;
}
static double cpu(void) { // ms of processor time so far, from the scheduler's nanoseconds of every thread
    char cmd[200];
    snprintf(cmd, sizeof cmd, "cat /proc/%d/task/*/schedstat | awk '{s+=$1} END {printf \"%%.3f\", s/1e6}'", child);
    FILE *f = popen(cmd, "r");
    double v = 0;
    if (fscanf(f, "%lf", &v) != 1) v = 0;
    pclose(f);
    return v;
}
static void memory(const char *when) {
    char path[64], line[200];
    long pss = 0, private = 0, v;
    snprintf(path, sizeof path, "/proc/%d/smaps_rollup", child);
    FILE *f = fopen(path, "r");
    while (f && fgets(line, sizeof line, f)) {
        if (sscanf(line, "Pss: %ld", &v) == 1) pss = v;
        if (sscanf(line, "Private_Clean: %ld", &v) == 1 || sscanf(line, "Private_Dirty: %ld", &v) == 1) private += v;
    }
    if (f) fclose(f);
    printf("%s_pss_mb %.1f\n%s_private_mb %.1f\n", when, pss / 1024., when, private / 1024.);
}
// Waits for the window to change. Returns the time, or -1 after `limit` ms.
static double changed(double limit) {
    double stop = ms() + limit;
    for (;;) {
        while (XPending(d)) {
            XEvent e;
            XNextEvent(d, &e);
            if (e.type == damage_event + XDamageNotify) {
                double at = ms();
                XDamageSubtract(d, ((XDamageNotifyEvent *)&e)->damage, None, None);
                return at;
            }
        }
        double left = stop - ms();
        if (left <= 0) return -1;
        XFlush(d);
        struct pollfd p = {ConnectionNumber(d), POLLIN, 0};
        poll(&p, 1, (int)left + 1);
    }
}
static double quiet(double for_ms, double limit) { // when it last changed before a pause
    double last = ms(), stop = last + limit, at;
    while (ms() < stop && (at = changed(for_ms)) >= 0) last = at;
    return last;
}
// A sum of three lines across the window. Some programs show the same picture again for a while after
// a key, so only a different sum counts as an answer.
static unsigned long picture(Window w) {
    XWindowAttributes a;
    unsigned long sum = 5381;
    if (!XGetWindowAttributes(d, w, &a)) return 0;
    for (int part = 1; part < 6; part += 2) {
        XImage *i = XGetImage(d, w, 0, a.height * part / 8, a.width, 1, AllPlanes, ZPixmap);
        if (!i) return 0;
        for (int b = 0; b < i->bytes_per_line; b++) sum = sum * 33 + (unsigned char)i->data[b];
        XDestroyImage(i);
    }
    return sum;
}
static double altered(Window w, unsigned long before, double limit) {
    double stop = ms() + limit, at;
    while ((at = changed(stop - ms())) >= 0)
        if (picture(w) != before) return at;
    return -1;
}
static bool is_drawn(Window w) { // more than one color in a line across the window
    XWindowAttributes a;
    if (!XGetWindowAttributes(d, w, &a) || a.map_state != IsViewable) return false;
    for (int y = a.height / 8; y < a.height; y += a.height / 8) {
        XImage *i = XGetImage(d, w, 0, y, a.width, 1, AllPlanes, ZPixmap);
        if (!i) return false;
        bool differs = false;
        for (int x = 1; x < a.width && !differs; x++) differs = XGetPixel(i, x, 0) != XGetPixel(i, 0, 0);
        XDestroyImage(i);
        if (differs) return true;
    }
    return false;
}
static int ignore(Display *x, XErrorEvent *e) { return (void)x, (void)e, 0; }
static Window find(Window w, const char *title) {
    char *name = NULL;
    if (XFetchName(d, w, &name) && name && !strcmp(name, title)) return XFree(name), w;
    if (name) XFree(name);
    Window root, parent, *kids = NULL, got = 0;
    unsigned n = 0;
    if (XQueryTree(d, w, &root, &parent, &kids, &n))
        for (unsigned i = 0; i < n && !got; i++) got = find(kids[i], title);
    if (kids) XFree(kids);
    return got;
}
static void key(KeySym sym) {
    KeyCode code = XKeysymToKeycode(d, sym);
    XTestFakeKeyEvent(d, code, True, 0);
    XTestFakeKeyEvent(d, code, False, 0);
    XFlush(d);
}
static int by_value(const void *a, const void *b) { return *(double *)a > *(double *)b ? 1 : -1; }
static void spread(const char *name, double *v, int n) {
    if (!n) return;
    qsort(v, n, sizeof *v, by_value);
    printf("%s_best %.2f\n%s_median %.2f\n%s_p95 %.2f\n%s_worst %.2f\n", name, v[0], name, v[n / 2], name, v[(int)(n * .95)], name, v[n - 1]);
}
static int run(int times, char **program) {
    double wall[200], used[200], peak[200];
    for (int i = 0; i < times && i < 200; i++) {
        double start = ms();
        int status;
        struct rusage u;
        if (!(child = fork())) {
            freopen("/dev/null", "w", stdout);
            execvp(program[0], program);
            _exit(127);
        }
        wait4(child, &status, 0, &u);
        if (status) return fprintf(stderr, "%s failed\n", program[0]), 1;
        wall[i] = ms() - start;
        used[i] = u.ru_utime.tv_sec * 1e3 + u.ru_utime.tv_usec / 1e3 + u.ru_stime.tv_sec * 1e3 + u.ru_stime.tv_usec / 1e3;
        peak[i] = u.ru_maxrss / 1024.;
    }
    spread("wall_ms", wall, times);
    spread("cpu_ms", used, times);
    spread("peak_mb", peak, times);
    return 0;
}
int main(int argc, char **argv) {
    if (argc > 3 && !strcmp(argv[1], "run")) return run(atoi(argv[2]), argv + 3);
    if (argc < 5) return fputs("see the top of measure.c\n", stderr), 1;
    argv++;
    setvbuf(stdout, NULL, _IOLBF, 0);
    d = XOpenDisplay(NULL);
    int error;
    XSetErrorHandler(ignore);
    XDamageQueryExtension(d, &damage_event, &error);
    double idle = atof(argv[2]) * 1000, start = ms();
    if (!(child = fork())) {
        freopen("/tmp/window-app.log", "w", stderr);
        freopen("/dev/null", "w", stdout);
        execvp(argv[3], argv + 3);
        _exit(127);
    }
    Window w = 0;
    XWindowAttributes a;
    while (!(w = find(DefaultRootWindow(d), argv[1])) && ms() < start + 20000) usleep(1000);
    while (XGetWindowAttributes(d, w, &a) && a.map_state != IsViewable && ms() < start + 20000) usleep(500);
    printf("window_ms %.1f\n", ms() - start);
    while (!is_drawn(w) && ms() < start + 20000) usleep(500);
    printf("drawn_ms %.1f\n", ms() - start);
    XDamageCreate(d, w, XDamageReportNonEmpty);
    printf("settled_ms %.1f\n", quiet(700, 15000) - start);
    printf("start_cpu_ms %.1f\n", cpu());
    memory("open");
    // Keys switch the page: c cost, t tokens, l limits.
    XWindowAttributes g;
    Window other;
    int x, y;
    XGetWindowAttributes(d, w, &g);
    XTranslateCoordinates(d, w, DefaultRootWindow(d), 0, 0, &x, &y, &other);
    XTestFakeMotionEvent(d, -1, x + g.width / 2, y + g.height - 6, 0);
    XTestFakeButtonEvent(d, 1, True, 0);
    XTestFakeButtonEvent(d, 1, False, 0);
    quiet(400, 3000);
    double seen[KEYS];
    int n = 0;
    KeySym keys[] = {XK_c, XK_t, XK_l};
    double used = cpu();
    for (int i = 0; i < KEYS; i++) {
        unsigned long before = picture(w);
        double at = ms();
        key(keys[i % 3]);
        double answer = altered(w, before, 500);
        if (answer >= 0) seen[n++] = answer - at;
        usleep(60000);
    }
    printf("key_changes %d\nkey_cpu_ms %.2f\n", n, (cpu() - used) / KEYS);
    spread("key_ms", seen, n);
    // The pointer goes down and up the page for 4 seconds, 125 moves a second.
    key(XK_c);
    quiet(300, 2000);
    used = cpu();
    double begin = ms(), last = 0, gaps[4000];
    int frames = 0, moves = 0;
    while (ms() < begin + 4000) {
        int span = g.height - 120, p = (int)(moves++ * 6.) % (2 * span);
        XTestFakeMotionEvent(d, -1, x + g.width / 2 + p % 200, y + 80 + (p < span ? p : 2 * span - p), 0);
        XFlush(d);
        double next = begin + moves * 8;
        double at;
        while (ms() < next && (at = changed(next - ms())) >= 0) {
            if (last && frames < 4000) gaps[frames] = at - last;
            if (last) frames++;
            last = at;
        }
    }
    printf("sweep_frames %d\nsweep_cpu_percent %.1f\n", frames, (cpu() - used) / 40);
    spread("sweep_gap_ms", gaps, frames < 4000 ? frames : 4000);
    XTestFakeMotionEvent(d, -1, x + 5, y + g.height - 5, 0);
    quiet(500, 3000);
    used = cpu();
    begin = ms();
    int redraws = 0;
    while (ms() < begin + idle) redraws += changed(begin + idle - ms()) >= 0;
    printf("idle_cpu_percent %.4f\nidle_redraws %d\n", (cpu() - used) / idle * 100, redraws);
    memory("used");
    // Closing the window leaves the app in the tray.
    XEvent close = {.xclient = {.type = ClientMessage, .window = w, .message_type = XInternAtom(d, "WM_PROTOCOLS", 0), .format = 32}};
    close.xclient.data.l[0] = (long)XInternAtom(d, "WM_DELETE_WINDOW", 0);
    XSendEvent(d, w, False, NoEventMask, &close);
    XFlush(d);
    usleep(2000000);
    used = cpu();
    usleep((useconds_t)(idle * 1000));
    if (waitpid(child, NULL, WNOHANG)) return puts("left_after_close 1"), 0;
    printf("tray_cpu_percent %.4f\n", (cpu() - used) / idle * 100);
    memory("tray");
    kill(child, SIGTERM);
    waitpid(child, NULL, 0);
    return 0;
}
