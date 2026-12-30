#include <stdio.h>
#include <stdlib.h>
#include "lamp.h"

static Lamp s;

static void emit(const char *name)
{
    if (printf("%s %u\n", name, (unsigned)s.level) < 0)
        exit(1);
}

static void ticks(unsigned char down, unsigned n)
{
    while (n--) {
        lamp_tick(&s, down);
        emit(down ? "down" : "up");
    }
}

static void reset(void)
{
    lamp_init(&s);
    emit("reset");
    ticks(0, 3);
}

static void tap(void)
{
    ticks(1, 10);
    ticks(0, 3);
}

static void observe(unsigned char level)
{
    lamp_observe(&s, level);
    if (printf("level:%u %u\n", (unsigned)level, (unsigned)s.level) < 0)
        exit(1);
}

int main(void)
{
    unsigned i;
    unsigned long state = 8443;
    for (i = 0; i < 3; ++i) {
        reset();
        observe(40);
        if (i == 0) tap();
        else if (i == 1) ticks(1, 90);
        else { tap(); tap(); }
        lamp_fault(&s);
        emit("fault");
        ticks(0, 45);
        observe(41);
        ticks(1, 90);
        ticks(0, 45);
    }
    reset();
    for (i = 0; i < 256; ++i) {
        observe((unsigned char)i);
        tap();
        ticks(0, 30);
        tap();
        ticks(0, 30);
    }
    for (i = 0; i <= 31; ++i) {
        reset();
        tap();
        ticks(0, 30);
        tap();
        ticks(0, i);
        tap();
        ticks(0, 299);
        tap();
        tap();
        tap();
        ticks(0, 300);
        tap();
        ticks(0, 30);
        ticks(1, 500);
        ticks(0, 3);
        ticks(1, 500);
        ticks(0, 3);
    }
    reset();
    for (i = 0; i < 2500; ++i) {
        unsigned event;
        state = (1664525UL * state + 1013904223UL) & 0xffffffffUL;
        event = (unsigned)(state >> 28);
        if (event < 3) {
            observe((unsigned char)((state >> 8) % 91));
        } else {
            ticks(event & 1, 1 + ((state >> 16) & 127));
        }
    }
    return fflush(stdout) == 0 ? 0 : 1;
}
