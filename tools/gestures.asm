; Local touch only. Input 2 observes a level already resolved by stock code.
.equ event 0x61
.equ level 0x62
.equ memory 0x63
.equ observed 0x64
.equ phase 0x65
.equ samples 0x66
.equ releases 0x67
.equ flags 0x68
.equ brighter 0
.equ faulted 2
.equ pending 0x69
.equ low 0x6a
.equ high 0x6b
.equ status 3
.equ z 2
.equ carry 0
.equ hold 50
.equ minimum 10
.equ minimum_next 11
.equ validate_event 1
.equ clear_wait_releases 1
.equ validate_level 1
.equ ui_fault_latch 1
.equ ui_fault_direct 0

movr event 0
xoria 255
btrsc status z
goto reset
.if ui_fault_latch
btrsc flags faulted
return
.endif
xoria 15
btrsc status z
.if ui_fault_direct
goto clear_level
.endif
.if ui_fault_latch
goto fault
.endif
xoria 0xf0
btrsc status z
goto up
xoria 1
btrsc status z
goto down
.if validate_event
xoria 3
btrss status z
return
.endif
.if validate_level
movia 91
subar observed 0
btrsc status carry
return
.endif
movr observed 0
movar level
btrss status z
movar memory
call clear_timers
decrsz phase 0
goto wait
movr samples 0
btrss status z
goto wait
return
; Internal supervisor event, never a command from the radio.
.if ui_fault_latch
fault:
bsr flags faulted
goto clear_level
.endif
reset: movia 40
movar memory
movia 1
movar flags
clear_level: clrr level
call clear_timers
wait: clrr phase
.if clear_wait_releases
clrr releases
.endif
return
clear_timers: clrr pending
clrr low
clrr high
return
save: movar level
movar memory
return

; Phase 0: wait for release, 1: idle, 2: press, 3: ramp.
up: decr phase 0
btrsc status z
goto idle_tick
incr releases 0
movar releases
xoria 3
btrss status z
return
clrr releases
clrr samples
movr phase 0
btrsc status z
goto idle
btrsc phase 0
goto reverse
movia 1
movar phase
movr pending 0
btrss status z
goto enter_presets
movr low 0
iorar high 0
btrss status z
goto next_preset
movia 30
movar pending
return
next_preset: movr level 0
xoria 40
btrsc status z
goto local_medium
xoria 20
btrsc status z
goto local_high
enter_presets: clrr pending
local_low: movia 40
goto local_set
local_medium: movia 60
goto local_set
local_high: movia 90
local_set: call save
movia 44
movar low
bsr high 0
return
reverse: movia 1
xorar flags 1
idle: movia 1
movar phase
return

; Recover elapsed idle ticks from contacts too short to debounce.
idle_tick: movr pending 0
btrsc status z
goto preset_tick
decrsz pending 1
goto catch_up
movr level 0
btrsc status z
goto restore
clrr level
goto catch_up
preset_tick: movr low 0
btrss status z
goto dec_low
movr high 0
btrsc status z
goto catch_up
decr high 1
dec_low: decr low 1
goto catch_up
restore: movr memory 0
movar level
catch_up: movr samples 0
btrsc status z
return
decr samples 1
goto idle_tick

down: clrr releases
movr phase 0
btrsc status z
return
incr samples 1
decrsz phase 0
goto pressed
movr samples 0
xoria 3
btrsc status z
incr phase 1
return
pressed: btrsc phase 0
goto ramp
movr samples 0
xoria hold
btrss status z
return
incr phase 1
clrr samples
call clear_timers
movr level 0
btrss status z
goto on
bsr flags brighter
movia minimum
goto save
on: xoria 90
btrsc status z
bcr flags brighter
movia minimum_next
subar level 0
btrss status carry
bsr flags brighter
goto step
ramp: movr samples 0
xoria 4
btrss status z
return
clrr samples
step: btrss flags brighter
goto dim
movr level 0
xoria 90
btrsc status z
return
incr level 0
goto save
dim: movia minimum_next
subar level 0
btrss status carry
return
decr level 0
goto save
