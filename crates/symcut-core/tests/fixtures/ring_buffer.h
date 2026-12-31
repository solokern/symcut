#ifndef RING_BUFFER_H
#define RING_BUFFER_H

#include <stddef.h>
#include <stdint.h>

#define RING_BUFFER_MAX 4096
#define RING_MIN(a, b) ((a) < (b) ? (a) : (b))

#ifdef __cplusplus
extern "C" {
#endif

typedef struct ring_buffer {
    uint8_t *data;
    size_t capacity;
    size_t head;
    size_t length;
} ring_buffer_t;

typedef enum {
    RING_OK,
    RING_FULL,
    RING_EMPTY,
} ring_status_t;

typedef void (*ring_observer)(const ring_buffer_t *buffer, ring_status_t status);
typedef unsigned long ring_ticks;

struct ring_stats {
    size_t reads;
    size_t writes;
};

ring_buffer_t *ring_buffer_new(size_t capacity);
void ring_buffer_free(ring_buffer_t *buffer);
ring_status_t ring_buffer_write(ring_buffer_t *buffer, const uint8_t *bytes, size_t length);
size_t ring_buffer_read(ring_buffer_t *buffer, uint8_t *out, size_t length);

#ifdef __cplusplus
}
#endif

#endif
