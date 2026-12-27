// Events from the tray, notifications and background threads, for the window's thread to read.
#include "tu.h"
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <windows.h>
static SRWLOCK lock = SRWLOCK_INIT;
#define LOCK() AcquireSRWLockExclusive(&lock)
#define UNLOCK() ReleaseSRWLockExclusive(&lock)
#else
#include <pthread.h>
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
#define LOCK() pthread_mutex_lock(&lock)
#define UNLOCK() pthread_mutex_unlock(&lock)
#endif

#define WAKE_KIND 0x5455u // Blood's ui library ignores the unknown event kind, but ends its wait

typedef struct Node {
    TuEvent event;
    struct Node *next;
    char text[];
} Node;
static Node *first, *last;
static uint64_t window;
static TuPost post_event;

uint64_t tu_set_window(uint64_t host, TuPost post) {
    LOCK();
    window = host;
    post_event = post;
    UNLOCK();
    return 1;
}

uint64_t tu_wake(void) {
    LOCK();
    uint64_t host = window;
    TuPost post = post_event;
    UNLOCK();
    return host ? post(host, WAKE_KIND, 0, 0, 0) : 0;
}

void tu_push(uint32_t kind, int32_t a, int32_t b, int32_t c, int32_t d, const char *text) {
    size_t len = text ? strlen(text) : 0;
    Node *node = malloc(sizeof(Node) + len + 1);
    if (!node) return;
    node->event = (TuEvent){kind, a, b, c, d, (uint32_t)len};
    node->next = NULL;
    memcpy(node->text, text ? text : "", len + 1);
    LOCK();
    if (last) last->next = node;
    else first = node;
    last = node;
    UNLOCK();
    tu_wake();
}

uint64_t tu_next(TuEvent *out, uint8_t *text, size_t text_cap) {
    LOCK();
    Node *node = first;
    if (node) {
        first = node->next;
        if (!first) last = NULL;
    }
    UNLOCK();
    if (!node) return 0;
    *out = node->event;
    if (out->text_len > text_cap) out->text_len = (uint32_t)text_cap;
    memcpy(text, node->text, out->text_len);
    free(node);
    return 1;
}

static const uint8_t license[] = {
#embed "../../../LICENSE"
};
static const uint8_t notices[] = {
#embed "notices.txt"
};
uint64_t tu_embedded_len(uint32_t which) { return which ? sizeof notices : sizeof license; }
uint64_t tu_embedded_read(uint32_t which, uint8_t *out, size_t cap) {
    size_t len = tu_embedded_len(which);
    if (len > cap) return 0;
    memcpy(out, which ? notices : license, len);
    return len;
}
