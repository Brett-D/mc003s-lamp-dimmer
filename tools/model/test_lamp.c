#include "lamp.h"
#include <assert.h>
#include <stdio.h>

static Lamp s;

static void ticks(unsigned char down, unsigned int n)
{
    while (n--) {
        unsigned char old = s.level;
        unsigned char changed = lamp_tick(&s, down);
        assert(changed == (old != s.level));
        assert(!s.level || (s.level >= LAMP_MIN && s.level <= LAMP_MAX));
    }
}

static void short_press(void)
{
    ticks(1, 10);
    ticks(0, 3);
}

static void tap(void)
{
    short_press();
    ticks(0, 30);
}

static void check_presets(void)
{
    unsigned int gap;
    for (gap = 0; gap < 30; ++gap) {
        lamp_init(&s);
        ticks(0, 3);
        tap();
        short_press();
        ticks(0, gap);
        assert(s.level == 40);
        ticks(1, 10);
        assert(s.level == 40);
        ticks(0, 3);
        assert(s.level == 40);
        ticks(0, 299);
        short_press();
        assert(s.level == 60);
        short_press();
        assert(s.level == 90);
        short_press();
        assert(s.level == 40);
        ticks(0, 300);
        assert(s.level == 40);
        tap();
        assert(s.level == 0);
    }
    short_press();
    short_press();
    assert(s.level == 40);
    ticks(1, 50);
    ticks(0, 3);
    assert(s.level == 41);
    tap();
    assert(s.level == 0);

    tap();
    short_press();
    ticks(0, 29);
    ticks(1, 50);
    ticks(0, 3);
    assert(s.level == 40);
    short_press();
    ticks(0, 28);
    ticks(1, 2);
    ticks(0, 1);
    assert(s.level == 0);
    short_press();
    assert(lamp_observe(&s, 1));
    ticks(0, 35);
    assert(s.level == 1);
}

static void check_low_end(void)
{
    unsigned int n;
    lamp_init(&s);
    ticks(0, 3);
    for (n = 1; n <= 90; ++n) {
        assert(lamp_observe(&s, (unsigned char)n));
        tap();
        assert(s.level == 0);
        tap();
        assert(s.level == n);
    }
    assert(lamp_observe(&s, 1));
    ticks(1, 50);
    ticks(0, 3);
    assert(s.level == 2);
    ticks(1, 50);
    ticks(0, 3);
    assert(s.level == 3);
}

int main(void)
{
    lamp_init(&s);
    ticks(0, 3);
    tap();
    short_press();
    lamp_fault(&s);
    assert(!s.level && !s.tap_pending);
    ticks(0, 50);
    ticks(1, 200);
    ticks(0, 50);
    assert(!lamp_observe(&s, 40) && !s.level);
    lamp_init(&s);
    ticks(0, 3);
    assert(lamp_observe(&s, 40));
    short_press();
    assert(!lamp_observe(&s, 91));
    ticks(0, 30);
    assert(s.level == 0);
    check_presets();
    check_low_end();
    lamp_init(&s);
    ticks(1, 500);
    ticks(0, 3);
    assert(s.level == 0);
    ticks(1, 2);
    ticks(0, 3);
    assert(s.level == 0);
    ticks(1, 49);
    ticks(0, 2);
    assert(s.level == 0);
    ticks(0, 1);
    ticks(0, 29);
    assert(s.level == 0);
    ticks(0, 1);
    assert(s.level == 40);
    ticks(1, 50);
    assert(s.level == 41);
    ticks(0, 2);
    ticks(1, 4);
    ticks(0, 3);
    assert(s.level == 42);
    tap();
    assert(s.level == 0);
    tap();
    assert(s.level == 42);
    ticks(1, 50);
    ticks(0, 3);
    assert(s.level == 41);
    ticks(1, 2000);
    ticks(0, 3);
    assert(s.level == 90);
    ticks(1, 2000);
    ticks(0, 3);
    assert(s.level == 10);
    tap();
    ticks(1, 50);
    assert(s.level == 10);
    ticks(1, 4);
    ticks(0, 3);
    assert(s.level == 11);

    lamp_init(&s);
    ticks(0, 3);
    assert(lamp_observe(&s, 90));
    assert(lamp_observe(&s, 0));
    tap();
    assert(s.level == 90);
    ticks(1, 10);
    assert(lamp_observe(&s, 89));
    ticks(0, 3);
    assert(s.level == 89);
    ticks(1, 100);
    assert(lamp_observe(&s, 40));
    ticks(1, 200);
    ticks(0, 3);
    assert(s.level == 40);
    assert(!lamp_observe(&s, 0xff) && s.level == 40);
    puts("MC003S: single, double, preset, hold, memory, limit and external level checks passed.");
    return 0;
}
