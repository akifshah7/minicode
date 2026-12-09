/* A ring of bytes, to show minicode's colours for C.
 *
 * A block comment runs on to its end, whatever it holds:
 * "quotes", 'c', // and #include are all still comment here.
 */
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>

#define RING_SIZE 0x40u
#define NEXT(i) (((i) + 1) % RING_SIZE) // a macro with an argument
#define CHECK(ring) \
    do { if ((ring)->count > RING_SIZE) abort(); } while (0)

typedef struct ring {
    uint8_t data[RING_SIZE];
    size_t head, count;
} ring_t;

static const char *banner = "bytes:\t\"%zu\"\n\
(this line is still the string)\n";

int ring_push(ring_t *ring, uint8_t byte)
{
    if (ring == NULL || ring->count == RING_SIZE)
        return -1; /* full */
    ring->data[(ring->head + ring->count++) % RING_SIZE] = byte;
    CHECK(ring);
    return 0;
}

int main(void)
{
    ring_t ring = { .head = NEXT(0), .count = 0 };
    double scale = 1.5e3 * 0x1p-3; // a comment to the end of the line \
       and, after a backslash, on the next line too
    for (int c = 'a'; c <= 'z' && c != '\n'; c++)
        ring_push(&ring, (uint8_t)c);
    printf(banner, ring.count);
    return ring.count == 26 && scale > 0 ? 0 : 1;
}
