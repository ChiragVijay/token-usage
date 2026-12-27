// Linux: the tray icon with AppIndicator and GTK, notifications over D-Bus, and libcurl.
#include "tu.h"
#include "wire.h"
#include <curl/curl.h>
#include <gtk/gtk.h>
#include <libayatana-appindicator/app-indicator.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/file.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

// ---- the tray icon. GTK owns it and runs its own loop on a thread of its own.

static AppIndicator *indicator;
static GMutex ready_lock;
static GCond ready;
static int started; // 0 waiting, 1 up, 2 failed
static GdkRectangle screen;

static void chosen(GtkMenuItem *item, gpointer which) {
    (void)item;
    tu_push(TU_MENU, GPOINTER_TO_INT(which), 0, 0, 0, NULL);
}
// AppIndicator reads its icon from a file.
static char *icon_file(const uint8_t *rgba, uint32_t size) {
    static int turn;
    g_autofree char *folder = g_build_filename(g_get_user_runtime_dir(), "token-usage", NULL);
    g_mkdir_with_parents(folder, 0700);
    char *path = g_strdup_printf("%s/tray-%d-%d.png", folder, (int)getpid(), turn++ & 1);
    GdkPixbuf *image = gdk_pixbuf_new_from_data(rgba, GDK_COLORSPACE_RGB, TRUE, 8, (int)size, (int)size, (int)size * 4, NULL, NULL);
    gdk_pixbuf_save(image, path, "png", NULL, NULL);
    g_object_unref(image);
    return path;
}
typedef struct Icon {
    uint8_t *rgba;
    uint32_t size;
    char *tip;
} Icon;
static gboolean change(gpointer data) {
    Icon *icon = data;
    if (indicator) {
        g_autofree char *path = icon_file(icon->rgba, icon->size);
        app_indicator_set_icon_full(indicator, path, "Token Usage");
        app_indicator_set_title(indicator, icon->tip);
    }
    g_free(icon->rgba);
    g_free(icon->tip);
    g_free(icon);
    return G_SOURCE_REMOVE;
}
static gpointer tray_thread(gpointer data) {
    Icon *icon = data;
    bool up = gtk_init_check(NULL, NULL);
    if (up) {
        static const char *items[] = {"Open Token Usage", "Quick view", "Refresh usage", NULL, "Quit Token Usage"};
        GtkWidget *menu = gtk_menu_new();
        for (int i = 0, id = 0; i < 5; i++) {
            GtkWidget *item = items[i] ? gtk_menu_item_new_with_label(items[i]) : gtk_separator_menu_item_new();
            if (items[i]) g_signal_connect(item, "activate", G_CALLBACK(chosen), GINT_TO_POINTER(id++));
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), item);
        }
        gtk_widget_show_all(menu);
        g_autofree char *path = icon_file(icon->rgba, icon->size);
        indicator = app_indicator_new("token-usage", path, APP_INDICATOR_CATEGORY_APPLICATION_STATUS);
        app_indicator_set_status(indicator, APP_INDICATOR_STATUS_ACTIVE);
        app_indicator_set_title(indicator, "Token Usage");
        app_indicator_set_menu(indicator, GTK_MENU(menu));
        GdkMonitor *monitor = gdk_display_get_primary_monitor(gdk_display_get_default());
        if (!monitor) monitor = gdk_display_get_monitor(gdk_display_get_default(), 0);
        if (monitor) gdk_monitor_get_workarea(monitor, &screen);
    }
    g_mutex_lock(&ready_lock);
    started = up ? 1 : 2;
    g_cond_signal(&ready);
    g_mutex_unlock(&ready_lock);
    if (up) gtk_main();
    return NULL;
}
static Icon *icon_of(const uint8_t *rgba, size_t len, uint32_t size, const uint8_t *tip, size_t tip_len) {
    Icon *icon = g_new0(Icon, 1);
    icon->rgba = g_memdup2(rgba, len);
    icon->size = size;
    icon->tip = g_strndup((const char *)tip, tip_len);
    return icon;
}
uint64_t tu_tray_open(const uint8_t *rgba, size_t len, uint32_t size) {
    if (started || len != (size_t)size * size * 4) return 0;
    g_thread_unref(g_thread_new("tray", tray_thread, icon_of(rgba, len, size, NULL, 0)));
    g_mutex_lock(&ready_lock);
    while (!started) g_cond_wait(&ready, &ready_lock);
    g_mutex_unlock(&ready_lock);
    return started == 1;
}
uint64_t tu_tray_show(const uint8_t *rgba, size_t len, uint32_t size, const uint8_t *tip, size_t tip_len) {
    if (started != 1 || len != (size_t)size * size * 4) return 0;
    g_idle_add(change, icon_of(rgba, len, size, tip, tip_len));
    return 1;
}
void tu_tray_close(void) {}
uint64_t tu_light_taskbar(void) { return 0; }

// ---- notifications. Clicks arrive as a signal on the GTK thread.

#define SERVICE "org.freedesktop.Notifications"
#define PLACE "/org/freedesktop/Notifications"
#define NOT_RUNNING "This desktop has no notification service running."
static GArray *sent;
typedef struct Notice {
    char *title, *body;
} Notice;

static void invoked(GDBusConnection *bus, const char *from, const char *path, const char *interface, const char *signal,
                    GVariant *details, gpointer data) {
    (void)bus, (void)from, (void)path, (void)interface, (void)signal, (void)data;
    guint32 id = 0;
    g_variant_get(details, "(u&s)", &id, NULL);
    for (guint i = 0; i < sent->len; i++)
        if (g_array_index(sent, guint32, i) == id) return tu_push(TU_ALERT_OPENED, 0, 0, 0, 0, NULL);
}
static void answered(GObject *bus, GAsyncResult *result, gpointer data) {
    (void)data;
    GVariant *reply = g_dbus_connection_call_finish(G_DBUS_CONNECTION(bus), result, NULL);
    if (!reply) return tu_push(TU_ALERT_FAILED, 0, 0, 0, 0, NOT_RUNNING);
    guint32 id;
    g_variant_get(reply, "(u)", &id);
    g_array_append_val(sent, id);
    g_variant_unref(reply);
}
static gboolean notify(gpointer data) {
    static GDBusConnection *bus;
    Notice *notice = data;
    if (!bus && (bus = g_bus_get_sync(G_BUS_TYPE_SESSION, NULL, NULL))) {
        sent = g_array_new(FALSE, FALSE, sizeof(guint32));
        g_dbus_connection_signal_subscribe(bus, SERVICE, SERVICE, "ActionInvoked", PLACE, NULL, G_DBUS_SIGNAL_FLAGS_NONE,
                                           invoked, NULL, NULL);
    }
    if (bus) {
        const char *actions[] = {"default", "Open", NULL};
        GVariantBuilder hints;
        g_variant_builder_init(&hints, G_VARIANT_TYPE("a{sv}"));
        g_variant_builder_add(&hints, "{sv}", "desktop-entry", g_variant_new_string("token-usage"));
        g_autofree char *body = g_markup_escape_text(notice->body, -1); // some desktops read it as markup
        g_dbus_connection_call(bus, SERVICE, PLACE, SERVICE, "Notify",
                               g_variant_new("(susss^asa{sv}i)", "Token Usage", 0, "token-usage", notice->title, body, actions,
                                             &hints, -1),
                               NULL, G_DBUS_CALL_FLAGS_NONE, 5000, NULL, answered, NULL);
    } else {
        tu_push(TU_ALERT_FAILED, 0, 0, 0, 0, NOT_RUNNING);
    }
    g_free(notice->title);
    g_free(notice->body);
    g_free(notice);
    return G_SOURCE_REMOVE;
}
uint64_t tu_notify(const uint8_t *title, size_t title_len, const uint8_t *body, size_t body_len, const uint8_t *icon,
                   size_t icon_len) {
    (void)icon, (void)icon_len;
    Notice *notice = g_new0(Notice, 1);
    notice->title = g_strndup((const char *)title, title_len);
    notice->body = g_strndup((const char *)body, body_len);
    g_idle_add(notify, notice);
    return 1;
}
uint64_t tu_notify_blocked(void) { return 0; }

// ---- choosing a file or folder

typedef struct Pick {
    int32_t id;
    uint32_t kind;
    char *title, *name;
} Pick;
static gboolean pick(gpointer data) {
    Pick *p = data;
    GtkFileChooserAction action = p->kind == 0 ? GTK_FILE_CHOOSER_ACTION_SELECT_FOLDER
                                : p->kind == 1 ? GTK_FILE_CHOOSER_ACTION_OPEN : GTK_FILE_CHOOSER_ACTION_SAVE;
    GtkFileChooserNative *dialog = gtk_file_chooser_native_new(p->title[0] ? p->title : NULL, NULL, action, NULL, NULL);
    if (p->kind == 2) {
        gtk_file_chooser_set_current_name(GTK_FILE_CHOOSER(dialog), p->name);
        gtk_file_chooser_set_do_overwrite_confirmation(GTK_FILE_CHOOSER(dialog), TRUE);
    }
    g_autofree char *path = gtk_native_dialog_run(GTK_NATIVE_DIALOG(dialog)) == GTK_RESPONSE_ACCEPT
                                ? gtk_file_chooser_get_filename(GTK_FILE_CHOOSER(dialog)) : NULL;
    g_object_unref(dialog);
    tu_push(TU_PICKED, p->id, 0, 0, 0, path);
    g_free(p->title);
    g_free(p->name);
    g_free(p);
    return G_SOURCE_REMOVE;
}
uint64_t tu_pick(int32_t id, uint32_t kind, const uint8_t *title, size_t title_len, const uint8_t *name, size_t name_len) {
    if (started != 1) return 0;
    Pick *p = g_new0(Pick, 1);
    *p = (Pick){id, kind, g_strndup((const char *)title, title_len), g_strndup((const char *)name, name_len)};
    g_idle_add(pick, p);
    return 1;
}

// ---- one copy at a time. The system drops the lock when the app ends, however it ends.

static gpointer answer_starts(gpointer door) {
    for (;;) {
        int caller = accept(GPOINTER_TO_INT(door), NULL, NULL);
        if (caller < 0) return NULL;
        close(caller);
        tu_push(TU_MENU, 0, 0, 0, 0, NULL);
    }
}
uint64_t tu_only_copy(uint64_t in_tray, const uint8_t *folder, size_t len) {
    g_autofree char *base = g_strndup((const char *)folder, len);
    g_autofree char *lock = g_build_filename(base, "instance.lock", NULL);
    struct sockaddr_un door = {.sun_family = AF_UNIX};
    g_snprintf(door.sun_path, sizeof door.sun_path, "%s/instance.sock", base);
    g_mkdir_with_parents(base, 0700);
    int file = open(lock, O_CREAT | O_RDWR | O_CLOEXEC, 0600); // held until this process ends
    if (file < 0) return 1;                                    // opening is safer than leaving without a lock
    int line = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (flock(file, LOCK_EX | LOCK_NB)) {
        // Without an answer the running copy cannot be shown, so this one opens.
        return !in_tray && connect(line, (struct sockaddr *)&door, sizeof door) != 0;
    }
    unlink(door.sun_path);
    if (!bind(line, (struct sockaddr *)&door, sizeof door) && !listen(line, 4))
        g_thread_unref(g_thread_new("starts", answer_starts, GINT_TO_POINTER(line)));
    return 1;
}
void tu_leave(void) { _exit(0); }
uint64_t tu_screen(int32_t x, int32_t y, int32_t *rect, size_t len) {
    (void)x, (void)y;
    if (started != 1 || len < 4 || !screen.width) return 0;
    rect[0] = screen.x, rect[1] = screen.y, rect[2] = screen.width, rect[3] = screen.height;
    return 1;
}

// ---- what only Windows has

uint64_t tu_title_bar(uint32_t background, uint32_t text, uint64_t dark) { return (void)background, (void)text, (void)dark, 0; }
uint64_t tu_place(int32_t *rect, size_t len) { return (void)rect, (void)len, 0; }
uint64_t tu_on_screen(int32_t x, int32_t y, int32_t w, int32_t h) { return (void)w, (void)h, x > -40 && y > -10; }
uint64_t tu_present(void) { return 0; }
int64_t tu_reg_read(const uint8_t *k, size_t kl, const uint8_t *n, size_t nl, uint32_t kind, uint8_t *out, size_t cap) {
    return (void)k, (void)kl, (void)n, (void)nl, (void)kind, (void)out, (void)cap, -1;
}
int64_t tu_reg_write(const uint8_t *k, size_t kl, const uint8_t *n, size_t nl, uint32_t kind, const uint8_t *v, size_t vl) {
    return (void)k, (void)kl, (void)n, (void)nl, (void)kind, (void)v, (void)vl, -1;
}
int64_t tu_reg_delete(const uint8_t *k, size_t kl, const uint8_t *n, size_t nl) { return (void)k, (void)kl, (void)n, (void)nl, -1; }
int64_t tu_folder(uint32_t which, uint8_t *out, size_t cap) { return (void)which, (void)out, (void)cap, -1; }
int64_t tu_exe(uint8_t *out, size_t cap) { return readlink("/proc/self/exe", (char *)out, cap); }
uint64_t tu_process_id(void) { return (uint64_t)getpid(); }
uint64_t tu_process_of(const uint8_t *exe, size_t len) { return (void)exe, (void)len, 0; }
uint64_t tu_stop(uint64_t process) { return (void)process, 0; }
uint64_t tu_locked(const uint8_t *path, size_t len) { return (void)path, (void)len, 0; }
uint64_t tu_exe_version(const uint8_t *path, size_t len) { return (void)path, (void)len, 0; }
uint64_t tu_shortcut(const uint8_t *p, size_t pl, const uint8_t *t, size_t tl) { return (void)p, (void)pl, (void)t, (void)tl, 0; }
uint64_t tu_open_file(const uint8_t *path, size_t len) { return (void)path, (void)len, 0; }
int64_t tu_unwrap(const uint8_t *in, size_t len, uint8_t *out, size_t cap) { return (void)in, (void)len, (void)out, (void)cap, -1; }
int64_t tu_aes_open(const uint8_t *key, size_t key_len, const uint8_t *nonce, size_t nonce_len, const uint8_t *sealed,
                    size_t sealed_len, uint8_t *out, size_t cap) {
    return (void)key, (void)key_len, (void)nonce, (void)nonce_len, (void)sealed, (void)sealed_len, (void)out, (void)cap, -1;
}

// ---- https

typedef struct Answer {
    Blob *blob;
    FILE *file;
    uint64_t most;
    CURL *call;
    bool too_long;
} Answer;
static size_t take(char *data, size_t one, size_t n, void *to) {
    Answer *a = to;
    long code = 0;
    curl_easy_getinfo(a->call, CURLINFO_RESPONSE_CODE, &code);
    if (a->file) return code == 200 ? fwrite(data, one, n, a->file) : n;
    Blob *b = a->blob;
    if (b->len + n > a->most) return a->too_long = true, 0;
    if (b->len + n > b->cap) {
        size_t cap = (b->cap + n) * 2;
        uint8_t *more = realloc(b->data, cap);
        if (!more) return 0;
        b->data = more;
        b->cap = cap;
    }
    memcpy(b->data + b->len, data, n);
    b->len += n;
    return n;
}
int64_t tu_http(const uint8_t *request, size_t request_len, const uint8_t *path, size_t path_len, uint64_t *body) {
    static gsize once;
    if (g_once_init_enter(&once)) {
        curl_global_init(CURL_GLOBAL_DEFAULT);
        g_once_init_leave(&once, 1);
    }
    *body = 0;
    const uint8_t *at = request, *end = request + request_len, *s;
    size_t len;
    s = line(&at, end, &len);
    g_autofree char *method = g_strndup((const char *)s, len);
    s = line(&at, end, &len);
    g_autofree char *url = g_strndup((const char *)s, len);
    CURL *call = curl_easy_init();
    if (!call) return 0;
    Answer answer = {.blob = calloc(1, sizeof(Blob)), .call = call};
    curl_easy_setopt(call, CURLOPT_URL, url);
    curl_easy_setopt(call, CURLOPT_PROTOCOLS_STR, "https");
    curl_easy_setopt(call, CURLOPT_REDIR_PROTOCOLS_STR, "https");
    curl_easy_setopt(call, CURLOPT_NOSIGNAL, 1L);
    curl_easy_setopt(call, CURLOPT_ACCEPT_ENCODING, "");
    curl_easy_setopt(call, CURLOPT_CONNECTTIMEOUT_MS, (long)number(&at, end));
    curl_easy_setopt(call, CURLOPT_TIMEOUT_MS, (long)number(&at, end));
    answer.most = number(&at, end);
    curl_easy_setopt(call, CURLOPT_FOLLOWLOCATION, (long)number(&at, end));
    struct curl_slist *headers = NULL;
    while (at < end) {
        s = line(&at, end, &len);
        if (!len) break;
        g_autofree char *h = g_strndup((const char *)s, len);
        headers = curl_slist_append(headers, h);
    }
    curl_easy_setopt(call, CURLOPT_HTTPHEADER, headers);
    if (strcmp(method, "GET")) {
        curl_easy_setopt(call, CURLOPT_POSTFIELDSIZE, (long)(end - at));
        curl_easy_setopt(call, CURLOPT_POSTFIELDS, at < end ? (const char *)at : "");
        curl_easy_setopt(call, CURLOPT_CUSTOMREQUEST, method);
    }
    if (path_len) {
        g_autofree char *to = g_strndup((const char *)path, path_len);
        answer.file = fopen(to, "wb");
    }
    curl_easy_setopt(call, CURLOPT_WRITEFUNCTION, take);
    curl_easy_setopt(call, CURLOPT_WRITEDATA, &answer);
    CURLcode result = path_len && !answer.file ? CURLE_WRITE_ERROR : curl_easy_perform(call);
    long status = 0;
    if (result == CURLE_OK) curl_easy_getinfo(call, CURLINFO_RESPONSE_CODE, &status);
    else if (answer.too_long) status = -1;
    if (answer.file && fclose(answer.file)) status = -2;
    curl_slist_free_all(headers);
    curl_easy_cleanup(call);
    if (status > 0) *body = (uint64_t)(uintptr_t)answer.blob;
    else tu_blob_free((uint64_t)(uintptr_t)answer.blob);
    return status;
}
