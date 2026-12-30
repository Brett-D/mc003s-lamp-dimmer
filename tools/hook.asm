; Target integration. Stock ROM is supplied separately and never rewritten in place.
.equ status 3
.equ z 2
.equ carry 0
.equ port_a 5
.equ timer_lo 0x26
.equ timer_hi 0x27
.equ sequence 0x39
.equ filtered 0x3c
.equ stock_level 0x40
.equ event 0x61
.equ request 0x62
.equ observed 0x64
.equ applied 0x6c
.equ last_sequence 0x6d
.equ watchdog 0x6e
.equ fault 0x6f
.equ saved_w 0x7c
.equ saved_status 0x7d
.equ ui 0x720
.equ stock_dimmer 0x194
.equ edge_return 0x2b4
.equ output_return 0x2c3
.equ timer_return 0x2c8
.equ init_return 0x3d3
.equ main_return 0x3e3

init: movar saved_w
swapr status 0
movar saved_status
bcr status 5
bcr status 6
clrr filtered
clrr applied
clrr watchdog
clrr fault
movr sequence 0
movar last_sequence
movia 255
movar event
call ui
goto restore_init

; Stock 033F clears RP1 before the foreground resumes at 03E3.
main: bcr status 6
movar saved_w
swapr status 0
movar saved_status
bcr status 5
btrss fault 0
goto check_radio
goto latched
check_radio: movr sequence 0
subar last_sequence 0
btrsc status z
goto local
movr sequence 0
movar last_sequence
clrr observed
movr timer_lo 0
iorar timer_hi 0
btrsc status z
goto observe
movr stock_level 0
movar observed
observe: movia 2
movar event
call ui
movr request 0
movar applied
goto restore
local: clrr event
movr filtered 0
andia 15
xoria 1
btrss status z
goto run_touch
movia 1
movar event
run_touch: call ui
movr request 0
subar applied 0
btrsc status z
goto restore
movr request 0
movar applied
movr request 0
btrsc status z
goto off
movar stock_level
call stock_dimmer
goto restore
off: clrr stock_level
clrr timer_lo
clrr timer_hi
bcr port_a 3
goto restore

latched: clrr stock_level
clrr timer_lo
clrr timer_hi
bcr port_a 3
clrr applied
movia 0xf0
movar event
call ui
restore: swapr saved_status 0
movar status
swapr saved_w 1
swapr saved_w 0
goto main_return
restore_init: swapr saved_status 0
movar status
swapr saved_w 1
swapr saved_w 0
goto init_return

; ISR entry has already selected bank zero. The stock ISR saves W/STATUS.
edge: btrss fault 0
goto edge_active
goto edge_fault
edge_active: btrsc fault 1
goto edge_check
bsr fault 1
goto edge_good
edge_check: movia 2
subar watchdog 0
btrss status carry
goto edge_fault
edge_good: clrr watchdog
movia 0x40
goto edge_return
edge_fault: bsr fault 0
clrr timer_lo
clrr timer_hi
bcr port_a 3
movia 0x40
goto edge_return

output: btrss fault 0
goto output_timer
goto output_off
output_timer: movr timer_lo 0
iorar timer_hi 0
btrsc status z
goto output_off
bsr port_a 3
goto output_return
output_off: bcr port_a 3
goto output_return

timer: btrss fault 0
goto timer_active
goto timer_reload
timer_active: incr watchdog 1
movia 32
subar watchdog 0
btrss status z
goto timer_reload
bsr fault 0
clrr timer_lo
clrr timer_hi
bcr port_a 3
timer_reload: movia 0x84
goto timer_return
