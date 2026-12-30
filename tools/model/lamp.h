#ifndef MC003S_LAMP_H
#define MC003S_LAMP_H

#include <limits.h>
#if UCHAR_MAX != 255
#error This draft requires 8-bit unsigned char
#endif

enum {
    LAMP_MIN = 1,
    LAMP_HOLD_MIN = 10,
    LAMP_MAX = 90
};

typedef struct {
    unsigned char level;       /* Requested level: 0 = off. Not a hardware setting. */
    unsigned char remembered;
    unsigned char phase;
    unsigned char samples;
    unsigned char release_samples;
    unsigned char brighter;
    unsigned char tap_pending;
    unsigned short preset_ticks;
    unsigned char faulted;
} Lamp;

void lamp_init(Lamp *lamp);
/* Internal supervision only. Reject all input until lamp_init. */
void lamp_fault(Lamp *lamp);

/* Call once per 10 ms with the logical state from a calibrated touch sensor.
   Returns 1 if the requested level changed, 0 otherwise. */
unsigned char lamp_tick(Lamp *lamp, unsigned char touched);

/* Notify once for an accepted external change, not every sample or RF repeat.
   The receiver owns packet decoding and level selection. Returns 0 if rejected. */
unsigned char lamp_observe(Lamp *lamp, unsigned char effective_level);

#endif
