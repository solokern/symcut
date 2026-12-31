#include "ring_buffer.h"

#include <stdlib.h>
#include <string.h>

#define CHECK(condition)   \
    do {                   \
        if (!(condition))  \
            abort();       \
    } while (0)

static ring_observer observer = NULL;
static const char *const names[] = { "ok {", "full", "empty" };

static size_t wrap(const ring_buffer_t *buffer, size_t index);

/* int commented_out(void) { return 1; } */
ring_buffer_t *ring_buffer_new(size_t capacity)
{
    if (capacity == 0 || capacity > RING_BUFFER_MAX) {
        return NULL;
    }
    ring_buffer_t *buffer = calloc(1, sizeof(*buffer));
    if (buffer == NULL) {
        return NULL;
    }
    buffer->data = malloc(capacity);
    if (buffer->data == NULL) {
        free(buffer);
        return NULL;
    }
    buffer->capacity = capacity;
    return buffer;
}

void ring_buffer_free(ring_buffer_t *buffer)
{
    if (buffer == NULL) {
        return;
    }
    free(buffer->data);
    free(buffer);
}

static size_t wrap(const ring_buffer_t *buffer, size_t index)
{
    return index % buffer->capacity;
}

ring_status_t ring_buffer_write(
    ring_buffer_t *buffer,
    const uint8_t *bytes, // may not overlap the buffer
    size_t length)
{
    CHECK(buffer != NULL);
    if (length > buffer->capacity - buffer->length) {
        if (observer != NULL) {
            observer(buffer, RING_FULL);
        }
        return RING_FULL;
    }
    size_t tail = wrap(buffer, buffer->head + buffer->length);
    size_t first = RING_MIN(length, buffer->capacity - tail);
    memcpy(buffer->data + tail, bytes, first);
    memcpy(buffer->data, bytes + first, length - first);
    buffer->length += length;
    return RING_OK;
}

size_t ring_buffer_read(ring_buffer_t *buffer, uint8_t *out, size_t length)
{
    CHECK(buffer != NULL);
    size_t available = RING_MIN(length, buffer->length);
    size_t first = RING_MIN(available, buffer->capacity - buffer->head);
    memcpy(out, buffer->data + buffer->head, first);
    memcpy(out + first, buffer->data, available - first);
    buffer->head = wrap(buffer, buffer->head + available);
    buffer->length -= available;
    return available;
}

const char *ring_status_name(ring_status_t status) {
    char brace = '}';
    return status <= RING_EMPTY && brace ? names[status] : "unknown";
}
