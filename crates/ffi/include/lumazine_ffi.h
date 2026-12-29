/* C ABI of lumazine-ffi (crates/ffi/src/lib.rs) for the KDE shell lumazine-kde.
 *
 * Operations, queries and their answers are UTF-8 JSON strings. Strings returned by the
 * library are freed with lz_string_free, images with lz_image_free. Every function is
 * panic-safe and accepts null pointers. Use one handle from one thread only.
 */
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LzShell LzShell;

/* width x height pixels, 4 channels (RGBA), bytes_per_channel 1 (8 bit) or 2 (16 bit, native
 * endian), rows without padding. data is null for an empty image, otherwise 8-byte aligned;
 * len is the number of bytes of pixel data. */
typedef struct LzImage {
    uint32_t width;
    uint32_t height;
    uint32_t bytes_per_channel;
    uint8_t* data;
    size_t len;
} LzImage;

LzShell* lz_create(bool persist_settings);
void lz_destroy(LzShell* handle);
void lz_string_free(char* text);
void lz_image_free(LzImage* image);

/* Increases with every change of the model. */
uint64_t lz_generation(LzShell* handle);

/* Named operation (crates/shell/src/ops.rs); args_json may be null. Returns JSON. */
char* lz_op(LzShell* handle, const char* name, const char* args_json);
/* Named query (crates/shell/src/vm.rs); args_json may be null. Returns JSON. */
char* lz_query(LzShell* handle, const char* name, const char* args_json);

/* 16-bit RGBA canvas preview (spread without text, or print sheet side), display space. */
bool lz_render_canvas(LzShell* handle, uint32_t dpi, LzImage* out);
/* 8-bit sRGB RGBA thumbnail of a spread. */
bool lz_spread_thumbnail(LzShell* handle, uint32_t index, uint32_t long_px, LzImage* out);
/* 8-bit sRGB RGBA thumbnail of a pool photo. */
bool lz_pool_thumbnail(LzShell* handle, uint64_t id, uint32_t max_w, uint32_t max_h,
                       LzImage* out);
/* 8-bit RGBA raster of a text frame of the active spread (not premultiplied). */
bool lz_text_box(LzShell* handle, uint64_t slot, float px_per_mm, LzImage* out);

/* Translation of an English UI text into the UI language. */
char* lz_tr(const char* english);
char* lz_language(void);
char* lz_version(void);

#ifdef __cplusplus
}
#endif
