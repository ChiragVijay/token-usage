// Tells the inbox in core which window to wake, and how.
#include <stdint.h>
typedef uint64_t (*TuPost)(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);
extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);
extern uint64_t tu_set_window(uint64_t host, TuPost post);
uint64_t tuw_wake_window(uint64_t host) { return tu_set_window(host, blood_ui_post_event); }
