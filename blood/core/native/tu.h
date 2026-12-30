// The parts of Token Usage that Blood's own libraries do not cover: the tray icon, notifications,
// the single-instance lock, the title bar color, the system's SQLite and its HTTPS client.
// Every function takes UTF-8 with a length and returns at once unless it says otherwise.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum {
    TU_MENU = 1,        // a: 0 open, 1 quick view, 2 refresh, 3 quit
    TU_TRAY_CLICK = 2,  // a, b, c, d: the icon's rectangle in physical pixels, 0 when unknown
    TU_ALERT_OPENED = 3,
    TU_ALERT_FAILED = 4, // text: the reason
    TU_PICKED = 6,       // a: the request's number, text: the chosen file or folder, empty when cancelled
    TU_WORK = 5,         // the app's own background work has something to say
};

typedef struct TuEvent {
    uint32_t kind;
    int32_t a, b, c, d;
    uint32_t text_len;
} TuEvent;

// inbox.c
void tu_push(uint32_t kind, int32_t a, int32_t b, int32_t c, int32_t d, const char *text);
uint64_t tu_next(TuEvent *out, uint8_t *text, size_t text_cap);
typedef uint64_t (*TuPost)(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);
uint64_t tu_set_window(uint64_t host, TuPost post);
uint64_t tu_wake(void);

// tray: win.c, linux.c. Pixels are RGBA, size x size.
uint64_t tu_tray_open(const uint8_t *rgba, size_t rgba_len, uint32_t size);
uint64_t tu_tray_show(const uint8_t *rgba, size_t rgba_len, uint32_t size, const uint8_t *tip, size_t tip_len);
void tu_tray_close(void);
uint64_t tu_light_taskbar(void);
// notifications. A click or a failure arrives as an event. `icon` is a PNG file, or empty.
uint64_t tu_notify(const uint8_t *title, size_t title_len, const uint8_t *body, size_t body_len,
                   const uint8_t *icon, size_t icon_len);
uint64_t tu_notify_blocked(void); // may take a moment
// Asks for a file or folder and returns at once; the answer is an event with the same `id`.
// kind: 0 a folder, 1 a CSV file to read, 2 a CSV file to write, with `name` as its suggested name.
uint64_t tu_pick(int32_t id, uint32_t kind, const uint8_t *title, size_t title_len, const uint8_t *name, size_t name_len);
// the main window
uint64_t tu_title_bar(uint32_t background, uint32_t text, uint64_t dark);
// 0: another copy runs, and it has been shown unless this start was into the tray. On Linux the copy
// that runs holds a lock in `folder` and answers beside it, with a TU_MENU event for each new start.
uint64_t tu_only_copy(uint64_t in_tray, const uint8_t *folder, size_t folder_len);
_Noreturn void tu_leave(void); // takes the tray icon away and ends the program
// The work area of the screen at a physical point, or of the main screen: x, y, width, height in
// logical pixels. 0 when unknown.
uint64_t tu_screen(int32_t x, int32_t y, int32_t *rect, size_t rect_len);
uint64_t tu_place(int32_t *rect, size_t rect_len); // x, y, width, height in logical pixels
uint64_t tu_on_screen(int32_t x, int32_t y, int32_t w, int32_t h);
uint64_t tu_present(void); // brings the window to the front
// the per-user registry on Windows. kind: 1 text, 3 bytes, 4 number. -1 when there is none.
int64_t tu_reg_read(const uint8_t *key, size_t key_len, const uint8_t *name, size_t name_len, uint32_t kind,
                    uint8_t *out, size_t out_cap);
int64_t tu_reg_write(const uint8_t *key, size_t key_len, const uint8_t *name, size_t name_len, uint32_t kind,
                     const uint8_t *value, size_t value_len);
int64_t tu_reg_delete(const uint8_t *key, size_t key_len, const uint8_t *name, size_t name_len);
// Folders the system names: 0 local app data, 1 roaming app data, 2 home, 3 system programs.
int64_t tu_folder(uint32_t which, uint8_t *out, size_t out_cap);
// The program that runs, and the installed copy of it. These answer 0 on Linux, which has no installer.
int64_t tu_exe(uint8_t *out, size_t out_cap);
uint64_t tu_process_id(void);
uint64_t tu_process_of(const uint8_t *exe, size_t exe_len); // 0 when it is not running
uint64_t tu_stop(uint64_t process);
uint64_t tu_locked(const uint8_t *path, size_t path_len); // whether a running copy keeps it from being replaced
uint64_t tu_exe_version(const uint8_t *path, size_t path_len); // higher for a newer one, 0 without
uint64_t tu_shortcut(const uint8_t *path, size_t path_len, const uint8_t *target, size_t target_len);
uint64_t tu_open_file(const uint8_t *path, size_t path_len);
// inbox.c. Files inside the program: 0 the app's license, 1 the notices of what it is built from.
uint64_t tu_embedded_len(uint32_t which);
uint64_t tu_embedded_read(uint32_t which, uint8_t *out, size_t out_cap);
// Cursor's saved login on Windows: AES-256-GCM with a key that Windows wraps for this account.
int64_t tu_unwrap(const uint8_t *in, size_t in_len, uint8_t *out, size_t out_cap);
int64_t tu_aes_open(const uint8_t *key, size_t key_len, const uint8_t *nonce, size_t nonce_len,
                    const uint8_t *sealed, size_t sealed_len, uint8_t *out, size_t out_cap);

// https: win.c with WinHTTP, linux.c with libcurl. Blocks. The request is lines: method, address,
// connect timeout, total timeout (both ms), most bytes, 1 to follow redirects, then headers, an
// empty line and the body. Returns the status, 0 when the server was not reached, -1 when the
// answer is too long. `path` saves the answer to a file instead.
int64_t tu_http(const uint8_t *request, size_t request_len, const uint8_t *path, size_t path_len, uint64_t *body);
uint64_t tu_blob_len(uint64_t blob);
uint64_t tu_blob_read(uint64_t blob, uint8_t *out, size_t out_cap);
void tu_blob_free(uint64_t blob);

// db.c: the system's own SQLite, so a database another program has open is read by the same rules.
uint64_t tu_db_open(const uint8_t *path, size_t path_len, uint32_t read_only, uint32_t busy_ms);
void tu_db_close(uint64_t db);
uint64_t tu_db_run(uint64_t db, const uint8_t *sql, size_t sql_len); // several statements, no rows
uint64_t tu_db_damaged(uint64_t db); // whether the last error says the file itself is broken
uint64_t tu_db_prepare(uint64_t db, const uint8_t *sql, size_t sql_len);
void tu_db_finish(uint64_t statement);
uint64_t tu_db_bind_text(uint64_t statement, uint32_t at, const uint8_t *text, size_t text_len);
uint64_t tu_db_bind_int(uint64_t statement, uint32_t at, int64_t value);
int64_t tu_db_step(uint64_t statement); // 1 a row, 0 the end, -1 an error
uint32_t tu_db_kind(uint64_t statement, uint32_t column); // 0 null, 1 integer, 2 real, 3 text, 4 blob
int64_t tu_db_int(uint64_t statement, uint32_t column);
double tu_db_real(uint64_t statement, uint32_t column);
uint64_t tu_db_len(uint64_t statement, uint32_t column);
uint64_t tu_db_bytes(uint64_t statement, uint32_t column, uint8_t *out, size_t out_cap);
