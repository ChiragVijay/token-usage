// Measures a program from outside, the same way for any program.
// clang -O2 measure.c -o measure.exe -luser32 -lgdi32 -lwinmm -lpsapi
// measure run TIMES PROGRAM [ARGS]: time and memory of a command.
// measure window TITLE IDLE_SECONDS PROGRAM [ARGS]: how long until a window is on the screen and has
// drawn, how long a key takes to change it, and the processor time and memory it uses. It reads the
// picture from the screen, so nothing else may cover the window.
#include <windows.h>
#include <psapi.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define KEYS 60
static PROCESS_INFORMATION child;
static double ms(void) {
    LARGE_INTEGER now, rate;
    QueryPerformanceCounter(&now);
    QueryPerformanceFrequency(&rate);
    return now.QuadPart * 1e3 / rate.QuadPart;
}
static double cpu(void) {
    FILETIME made, ended, kernel, user;
    GetProcessTimes(child.hProcess, &made, &ended, &kernel, &user);
    ULONGLONG k = ((ULONGLONG)kernel.dwHighDateTime << 32) + kernel.dwLowDateTime;
    ULONGLONG u = ((ULONGLONG)user.dwHighDateTime << 32) + user.dwLowDateTime;
    return (k + u) / 1e4;
}
static PROCESS_MEMORY_COUNTERS_EX used_memory(void) {
    PROCESS_MEMORY_COUNTERS_EX m = {.cb = sizeof m};
    GetProcessMemoryInfo(child.hProcess, (PROCESS_MEMORY_COUNTERS *)&m, sizeof m);
    return m;
}
static void memory(const char *when) {
    PROCESS_MEMORY_COUNTERS_EX m = used_memory();
    printf("%s_working_mb %.1f\n%s_private_mb %.1f\n", when, m.WorkingSetSize / 1048576., when, m.PrivateUsage / 1048576.);
}
static bool start(char **program, bool quiet) {
    char line[8192] = "";
    for (; *program; program++) snprintf(line + strlen(line), sizeof line - strlen(line), "\"%s\" ", *program);
    STARTUPINFOA info = {.cb = sizeof info};
    SECURITY_ATTRIBUTES share = {.nLength = sizeof share, .bInheritHandle = TRUE};
    if (quiet) {
        info.dwFlags = STARTF_USESTDHANDLES;
        info.hStdOutput = info.hStdError = CreateFileA("NUL", GENERIC_WRITE, 3, &share, OPEN_EXISTING, 0, NULL);
    }
    bool ok = CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &info, &child);
    if (quiet) CloseHandle(info.hStdOutput);
    return ok;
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
        double from = ms();
        DWORD code = 1;
        if (!start(program, true)) return fprintf(stderr, "%s did not start\n", program[0]), 1;
        WaitForSingleObject(child.hProcess, INFINITE);
        wall[i] = ms() - from;
        GetExitCodeProcess(child.hProcess, &code);
        if (code) return fprintf(stderr, "%s failed with %lu\n", program[0], code), 1;
        used[i] = cpu();
        peak[i] = used_memory().PeakWorkingSetSize / 1048576.;
        CloseHandle(child.hProcess);
        CloseHandle(child.hThread);
    }
    spread("wall_ms", wall, times);
    spread("cpu_ms", used, times);
    spread("peak_mb", peak, times);
    return 0;
}

static const char *wanted;
static BOOL CALLBACK is_it(HWND w, LPARAM out) {
    char title[200];
    DWORD owner;
    GetWindowThreadProcessId(w, &owner);
    if (owner != child.dwProcessId || !IsWindowVisible(w) || !GetWindowTextA(w, title, sizeof title) || strcmp(title, wanted)) return TRUE;
    *(HWND *)out = w;
    return FALSE;
}
static RECT inside(HWND w) {
    RECT r;
    POINT at = {0, 0};
    GetClientRect(w, &r);
    ClientToScreen(w, &at);
    OffsetRect(&r, at.x, at.y);
    return r;
}
// Three lines across the window: whether they hold more than one color, and a sum that stands for
// the picture.
static unsigned long long picture(HWND w, bool *drawn) {
    static HDC from, to;
    static HBITMAP bitmap;
    static DWORD *pixels;
    static int across;
    RECT r = inside(w);
    int width = r.right - r.left, height = r.bottom - r.top;
    if (width < 10) return 0;
    if (width != across) {
        from = GetDC(NULL);
        to = CreateCompatibleDC(from);
        BITMAPINFO info = {.bmiHeader = {.biSize = sizeof info.bmiHeader, .biWidth = width, .biHeight = -3, .biPlanes = 1, .biBitCount = 32}};
        bitmap = CreateDIBSection(to, &info, DIB_RGB_COLORS, (void **)&pixels, NULL, 0);
        SelectObject(to, bitmap);
        across = width;
    }
    for (int i = 0; i < 3; i++) BitBlt(to, 0, i, width, 1, from, r.left, r.top + height * (2 * i + 1) / 8, SRCCOPY);
    GdiFlush();
    unsigned long long sum = 5381;
    bool differs = false;
    for (int i = 0; i < width * 3; i++) {
        sum = sum * 33 + (pixels[i] & 0xffffff);
        differs |= (pixels[i] & 0xffffff) != (pixels[i / width * width] & 0xffffff);
    }
    if (drawn) *drawn = differs;
    return sum;
}
static double altered(HWND w, unsigned long long before, double limit) {
    double stop = ms() + limit;
    while (ms() < stop) {
        if (picture(w, NULL) != before) return ms();
        Sleep(1);
    }
    return -1;
}
static double settled(HWND w, double for_ms, double limit) { // when it last changed before a pause
    double last = ms(), stop = last + limit, at;
    while (ms() < stop && (at = altered(w, picture(w, NULL), for_ms)) >= 0) last = at;
    return last;
}
static void key(WORD code) {
    INPUT i[2] = {{.type = INPUT_KEYBOARD, .ki = {.wVk = code}}, {.type = INPUT_KEYBOARD, .ki = {.wVk = code, .dwFlags = KEYEVENTF_KEYUP}}};
    SendInput(2, i, sizeof *i);
}
static void click(void) {
    INPUT i[2] = {{.type = INPUT_MOUSE, .mi = {.dwFlags = MOUSEEVENTF_LEFTDOWN}}, {.type = INPUT_MOUSE, .mi = {.dwFlags = MOUSEEVENTF_LEFTUP}}};
    SendInput(2, i, sizeof *i);
}
int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    timeBeginPeriod(1);
    if (argc > 3 && !strcmp(argv[1], "run")) return run(atoi(argv[2]), argv + 3);
    if (argc < 5) return fputs("see the top of measure.c\n", stderr), 1;
    wanted = argv[2];
    double idle = atof(argv[3]) * 1000, from = ms();
    if (!start(argv + 4, false)) return fputs("it did not start\n", stderr), 1;
    HWND w = NULL;
    while (!w && ms() < from + 20000) {
        EnumWindows(is_it, (LPARAM)&w);
        if (!w) Sleep(1);
    }
    if (!w) return fputs("no window\n", stderr), 1;
    printf("window_ms %.1f\n", ms() - from);
    bool drawn = false;
    while (picture(w, &drawn), !drawn && ms() < from + 20000) Sleep(1);
    printf("drawn_ms %.1f\n", ms() - from);
    printf("settled_ms %.1f\n", settled(w, 700, 15000) - from);
    printf("start_cpu_ms %.1f\n", cpu());
    memory("open");
    RECT r = inside(w);
    int wide = r.right - r.left, high = r.bottom - r.top;
    printf("size %dx%d\n", wide, high);
    SetForegroundWindow(w);
    SetCursorPos(r.left + wide / 2, r.bottom - 6);
    click();
    settled(w, 400, 3000);
    printf("in_front %d\n", GetForegroundWindow() == w);
    // Keys switch the page: C cost, T tokens, L limits.
    double seen[KEYS];
    int n = 0;
    double used = cpu();
    for (int i = 0; i < KEYS; i++) {
        unsigned long long before = picture(w, NULL);
        double at = ms();
        key("CTL"[i % 3]);
        double answer = altered(w, before, 500);
        if (answer >= 0) seen[n++] = answer - at;
        Sleep(60);
    }
    printf("key_changes %d\nkey_cpu_ms %.2f\n", n, (cpu() - used) / KEYS);
    spread("key_ms", seen, n);
    // The pointer goes down and up the page for 4 seconds, 125 moves a second.
    key('C');
    settled(w, 300, 2000);
    used = cpu();
    double begin = ms();
    for (int moves = 0; ms() < begin + 4000; moves++) {
        int span = high - 120, p = moves * 6 % (2 * span);
        SetCursorPos(r.left + wide / 2 + p % 200, r.top + 80 + (p < span ? p : 2 * span - p));
        while (ms() < begin + (moves + 1) * 8) Sleep(1);
    }
    printf("sweep_cpu_percent %.1f\n", (cpu() - used) / 40);
    SetCursorPos(r.left + 5, r.bottom - 5);
    settled(w, 500, 3000);
    used = cpu();
    Sleep((DWORD)idle);
    printf("idle_cpu_percent %.4f\n", (cpu() - used) / idle * 100);
    memory("used");
    // Closing the window leaves the app in the tray.
    PostMessageA(w, WM_CLOSE, 0, 0);
    Sleep(2000);
    DWORD code = 0;
    GetExitCodeProcess(child.hProcess, &code);
    if (code != STILL_ACTIVE) return printf("left_after_close %lu\n", code), 0;
    printf("hidden_after_close %d\n", !IsWindowVisible(w));
    used = cpu();
    Sleep((DWORD)idle);
    printf("tray_cpu_percent %.4f\n", (cpu() - used) / idle * 100);
    memory("tray");
    // Starting it again brings the window of the running one back.
    PROCESS_INFORMATION first = child;
    if (start(argv + 4, false)) WaitForSingleObject(child.hProcess, 5000), TerminateProcess(child.hProcess, 0);
    Sleep(1500);
    printf("shown_by_second_start %d\n", !!IsWindowVisible(w));
    TerminateProcess(first.hProcess, 0);
    return 0;
}
