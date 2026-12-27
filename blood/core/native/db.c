// SQLite as the system ships it: winsqlite3 on Windows, libsqlite3 elsewhere.
#include "tu.h"
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <winsqlite/winsqlite3.h>
#else
#include <sqlite3.h>
#endif

#define DB(h) ((sqlite3 *)(uintptr_t)(h))
#define ST(h) ((sqlite3_stmt *)(uintptr_t)(h))

static char *text_of(const uint8_t *s, size_t len) {
    char *out = malloc(len + 1);
    if (!out) return NULL;
    memcpy(out, s, len);
    out[len] = 0;
    return out;
}
uint64_t tu_db_open(const uint8_t *path, size_t len, uint32_t read_only, uint32_t busy_ms) {
    char *name = text_of(path, len);
    sqlite3 *db = NULL;
    int flags = read_only ? SQLITE_OPEN_READONLY : SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE;
    int status = name ? sqlite3_open_v2(name, &db, flags | SQLITE_OPEN_NOMUTEX, NULL) : SQLITE_NOMEM;
    free(name);
    if (status != SQLITE_OK) {
        sqlite3_close(db);
        return 0;
    }
    sqlite3_busy_timeout(db, (int)busy_ms);
    return (uint64_t)(uintptr_t)db;
}
void tu_db_close(uint64_t db) { sqlite3_close_v2(DB(db)); }
uint64_t tu_db_run(uint64_t db, const uint8_t *sql, size_t len) {
    char *text = text_of(sql, len);
    int status = sqlite3_exec(DB(db), text, NULL, NULL, NULL);
    free(text);
    return status == SQLITE_OK;
}
uint64_t tu_db_damaged(uint64_t db) {
    int code = sqlite3_errcode(DB(db));
    return code == SQLITE_NOTADB || code == SQLITE_CORRUPT;
}
uint64_t tu_db_prepare(uint64_t db, const uint8_t *sql, size_t len) {
    sqlite3_stmt *st = NULL;
    if (sqlite3_prepare_v2(DB(db), (const char *)sql, (int)len, &st, NULL) != SQLITE_OK) return 0;
    return (uint64_t)(uintptr_t)st;
}
void tu_db_finish(uint64_t st) { sqlite3_finalize(ST(st)); }
uint64_t tu_db_bind_text(uint64_t st, uint32_t at, const uint8_t *text, size_t len) {
    return sqlite3_bind_text64(ST(st), (int)at, (const char *)text, len, SQLITE_TRANSIENT, SQLITE_UTF8) == SQLITE_OK;
}
uint64_t tu_db_bind_int(uint64_t st, uint32_t at, int64_t value) { return sqlite3_bind_int64(ST(st), (int)at, value) == SQLITE_OK; }
int64_t tu_db_step(uint64_t st) {
    int status = sqlite3_step(ST(st));
    return status == SQLITE_ROW ? 1 : status == SQLITE_DONE ? 0 : -1;
}
uint32_t tu_db_kind(uint64_t st, uint32_t column) {
    int kind = sqlite3_column_type(ST(st), (int)column);
    return kind == SQLITE_NULL ? 0 : (uint32_t)kind;
}
int64_t tu_db_int(uint64_t st, uint32_t column) { return sqlite3_column_int64(ST(st), (int)column); }
double tu_db_real(uint64_t st, uint32_t column) { return sqlite3_column_double(ST(st), (int)column); }
uint64_t tu_db_len(uint64_t st, uint32_t column) {
    sqlite3_column_blob(ST(st), (int)column);
    return (uint64_t)sqlite3_column_bytes(ST(st), (int)column);
}
uint64_t tu_db_bytes(uint64_t st, uint32_t column, uint8_t *out, size_t cap) {
    const void *data = sqlite3_column_blob(ST(st), (int)column);
    size_t len = (size_t)sqlite3_column_bytes(ST(st), (int)column);
    if (len > cap) return 0;
    if (len) memcpy(out, data, len);
    return len;
}
