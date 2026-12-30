// Which window the inbox in core wakes, and the files inside the program.
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef uint64_t (*TuPost)(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);
extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);
extern uint64_t tu_set_window(uint64_t host, TuPost post);
uint64_t tuw_wake_window(uint64_t host) { return tu_set_window(host, blood_ui_post_event); }

static const uint8_t regular[] = {
#embed "../../../assets/fonts/Figtree-Regular.ttf"
};
static const uint8_t medium[] = {
#embed "../../../assets/fonts/Figtree-Medium.ttf"
};
static const uint8_t semibold[] = {
#embed "../../../assets/fonts/Figtree-SemiBold.ttf"
};
static const uint8_t figures_regular[] = {
#embed "assets/Figures-Regular.ttf"
};
static const uint8_t figures_medium[] = {
#embed "assets/Figures-Medium.ttf"
};
static const uint8_t figures_semibold[] = {
#embed "assets/Figures-SemiBold.ttf"
};
static const uint8_t app_icon[] = {
#embed "../../../assets/AppIcon.png"
};
static const uint8_t white[] = {
#ifdef _WIN32
#embed "../../../assets/tray/white.rgba"
#else
#embed "../../../assets/tray/linux.rgba"
#endif
};
static const uint8_t white_alert[] = {
#ifdef _WIN32
#embed "../../../assets/tray/white-alert.rgba"
#else
#embed "../../../assets/tray/linux-alert.rgba"
#endif
};
static const uint8_t black[] = {
#embed "../../../assets/tray/black.rgba"
};
static const uint8_t black_alert[] = {
#embed "../../../assets/tray/black-alert.rgba"
};
static const struct {
    const uint8_t *data;
    size_t len;
} files[] = {{regular, sizeof regular}, {medium, sizeof medium}, {semibold, sizeof semibold},
             {figures_regular, sizeof figures_regular}, {figures_medium, sizeof figures_medium},
             {figures_semibold, sizeof figures_semibold}, {app_icon, sizeof app_icon},
             {white, sizeof white}, {white_alert, sizeof white_alert}, {black, sizeof black}, {black_alert, sizeof black_alert}};
uint64_t tuw_file_len(uint32_t which) { return which < sizeof files / sizeof *files ? files[which].len : 0; }
uint64_t tuw_file_read(uint32_t which, uint8_t *out, size_t cap) {
    size_t len = tuw_file_len(which);
    if (len > cap) return 0;
    memcpy(out, files[which].data, len);
    return len;
}

// The icons are masks of SIDE x SIDE. Each is scaled to the exact pixels it covers and colored.
#define SIDE 96
static const uint8_t icons[] = {
#embed "assets/icons.bin"
};
static double linear(double x) { return x <= 0.04045 ? x / 12.92 : pow((x + 0.055) / 1.055, 2.4); }
// The graphics card mixes colors in linear light, which makes thin dark lines on white too pale. So
// each share is changed to the one that looks like a plain mix with `on`, the page's color.
uint64_t tuw_icon(uint32_t which, uint32_t size, uint32_t rgb, uint32_t on, uint8_t *out, size_t cap) {
    if (!size || size > 256 || (size_t)size * size * 4 > cap || (which + 1) * SIDE * SIDE > sizeof icons) return 0;
    const uint8_t *mask = icons + which * SIDE * SIDE;
    double ink = (rgb >> 8 & 255) / 255.0, page = (on >> 8 & 255) / 255.0, range = linear(page) - linear(ink);
    for (uint32_t y = 0; y < size; y++) {
        for (uint32_t x = 0; x < size; x++) {
            double left = (double)x * SIDE / size, right = (double)(x + 1) * SIDE / size;
            double top = (double)y * SIDE / size, bottom = (double)(y + 1) * SIDE / size, sum = 0;
            for (int r = (int)top; r < SIDE && r < bottom; r++) {
                double tall = (bottom < r + 1 ? bottom : r + 1) - (top > r ? top : r);
                for (int c = (int)left; c < SIDE && c < right; c++)
                    sum += tall * ((right < c + 1 ? right : c + 1) - (left > c ? left : c)) * mask[r * SIDE + c];
            }
            uint8_t *to = out + (y * size + x) * 4;
            to[0] = (uint8_t)(rgb >> 16);
            to[1] = (uint8_t)(rgb >> 8);
            to[2] = (uint8_t)rgb;
            double share = sum / ((right - left) * (bottom - top)) / 255;
            if (fabs(range) > 0.02) share = (linear(page) - linear(ink * share + page * (1 - share))) / range;
            to[3] = (uint8_t)(share * 255 + 0.5);
        }
    }
    return 1;
}
