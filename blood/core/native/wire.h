// An answer in memory and the reader for tu_http's request. Included by the one file built per system.
#pragma once
#include "tu.h"
#include <stdlib.h>
#include <string.h>

typedef struct Blob {
    size_t len, cap;
    uint8_t *data;
} Blob;
uint64_t tu_blob_len(uint64_t blob) { return blob ? ((Blob *)(uintptr_t)blob)->len : 0; }
uint64_t tu_blob_read(uint64_t blob, uint8_t *out, size_t cap) {
    Blob *b = (Blob *)(uintptr_t)blob;
    if (!b || b->len > cap) return 0;
    memcpy(out, b->data, b->len);
    return b->len;
}
void tu_blob_free(uint64_t blob) {
    Blob *b = (Blob *)(uintptr_t)blob;
    if (b) free(b->data);
    free(b);
}
static const uint8_t *line(const uint8_t **at, const uint8_t *end, size_t *len) {
    const uint8_t *start = *at, *stop = memchr(start, '\n', (size_t)(end - start));
    if (!stop) stop = end;
    *len = (size_t)(stop - start);
    *at = stop < end ? stop + 1 : end;
    return start;
}
static uint64_t number(const uint8_t **at, const uint8_t *end) {
    size_t len;
    const uint8_t *s = line(at, end, &len);
    uint64_t n = 0;
    for (size_t i = 0; i < len; i++) n = n * 10 + (uint64_t)(s[i] - '0');
    return n;
}
