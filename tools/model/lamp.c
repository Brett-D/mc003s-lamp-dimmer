#include "lamp.h"

enum { WAIT_RELEASE, IDLE, PRESS, RAMP };
enum { DEBOUNCE = 3, HOLD = 50, STEP = 4, DOUBLE_TAP = 30, PRESET_IDLE = 300 };

static void request(Lamp *s, unsigned char level)
{
    s->level = level;
    if (level != 0)
        s->remembered = level;
}

void lamp_init(Lamp *s)
{
    request(s, 0);
    s->remembered = 40;
    s->phase = WAIT_RELEASE;
    s->samples = 0;
    s->release_samples = 0;
    s->brighter = 1;
    s->tap_pending = 0;
    s->preset_ticks = 0;
    s->faulted = 0;
}

void lamp_fault(Lamp *s)
{
    request(s, 0);
    s->faulted = 1;
    s->tap_pending = 0;
    s->preset_ticks = 0;
    s->phase = WAIT_RELEASE;
    s->samples = 0;
    s->release_samples = 0;
}

static void released_tap(Lamp *s)
{
    if (s->preset_ticks) {
        request(s, s->level == 40 ? 60 : s->level == 60 ? 90 : 40);
    } else if (s->tap_pending) {
        s->tap_pending = 0;
        request(s, 40);
    } else {
        s->tap_pending = DOUBLE_TAP;
        return;
    }
    s->preset_ticks = PRESET_IDLE;
}

static void ramp_step(Lamp *s)
{
    if (s->brighter) {
        if (s->level < LAMP_MAX)
            request(s, s->level + 1);
    } else if (s->level > LAMP_HOLD_MIN) {
        request(s, s->level - 1);
    }
}

static void touch_sample(Lamp *s, unsigned char touched)
{
    if (!touched) {
        if (s->phase == IDLE) {
            /* Resolve a pending tap only after any second contact is classified. */
            if (s->tap_pending) {
                if (s->tap_pending <= s->samples + 1) {
                    s->tap_pending = 0;
                    request(s, s->level ? 0 : s->remembered);
                } else {
                    s->tap_pending -= s->samples + 1;
                }
            }
            if (s->preset_ticks) {
                if (s->preset_ticks <= s->samples + 1)
                    s->preset_ticks = 0;
                else
                    s->preset_ticks -= s->samples + 1;
            }
            s->samples = 0;
            return;
        }
        if (++s->release_samples < DEBOUNCE)
            return;
        if (s->phase == PRESS)
            released_tap(s);
        else if (s->phase == RAMP)
            s->brighter = !s->brighter;
        s->phase = IDLE;
        s->samples = 0;
        s->release_samples = 0;
        return;
    }

    s->release_samples = 0;
    if (s->phase == WAIT_RELEASE)
        return;
    if (s->phase == IDLE) {
        if (++s->samples == DEBOUNCE)
            s->phase = PRESS;
        return;
    }
    if (s->phase == PRESS) {
        if (++s->samples < HOLD)
            return;
        s->phase = RAMP;
        s->samples = 0;
        s->tap_pending = 0;
        s->preset_ticks = 0;
        if (!s->level) {
            s->brighter = 1;
            request(s, LAMP_HOLD_MIN);
            return;
        }
        if (s->level == LAMP_MAX)
            s->brighter = 0;
        else if (s->level <= LAMP_HOLD_MIN)
            s->brighter = 1;
        ramp_step(s);
        return;
    }
    if (++s->samples == STEP) {
        s->samples = 0;
        ramp_step(s);
    }
}

unsigned char lamp_tick(Lamp *s, unsigned char touched)
{
    unsigned char before = s->level;
    if (s->faulted)
        return 0;
    touch_sample(s, touched);
    return s->level != before;
}

unsigned char lamp_observe(Lamp *s, unsigned char effective_level)
{
    if (s->faulted || effective_level > LAMP_MAX)
        return 0;
    request(s, effective_level);

    /* A finger still on the lamp must not undo a remote event on release. */
    s->tap_pending = 0;
    s->preset_ticks = 0;
    if (s->phase != IDLE || s->samples != 0) {
        s->phase = WAIT_RELEASE;
        s->samples = 0;
        s->release_samples = 0;
    }
    return 1;
}
