; UI-only diagnostic. Stock ISR bytes are unchanged; interrupts and output are disabled.
.equ status 3
.equ z 2
.equ carry 0
.equ port 5
.equ inten 0x0b
.equ intf 0x0c
.equ tmr 1
.equ tc 0x12
.equ filtered 0x3c
.equ event 0x61
.equ elapsed_lo 0x6c
.equ elapsed_hi 0x6d
.equ last_tmr 0x6e
.equ flags 0x6f
.equ stall_lo 0x7c
.equ stall_hi 0x7d
.equ baseline_hi 0x7e
.equ delta 0x7f
.equ ui 0x720
.equ touch_init 0x462
.equ touch_scan 0x5b0
.equ touch_ready 0x238
.equ threshold_low 0x38
.equ threshold_high 1
.equ stall_low 0x35
.equ stall_high 12

start: clrr inten
clrr intf
bcr status 5
bcr status 6
bcr port 3
bsr port 4
bsr status 5
bcr port 4
bsr port 3
movia 7
movar 1
bcr status 5
clrr tmr
bcr tc 7
clrr 0x11
clrr 0x14
clrr 0x26
clrr 0x27
clrr 0x40
clrr filtered
clrr elapsed_lo
clrr elapsed_hi
clrr last_tmr
clrr flags
clrr stall_lo
clrr stall_hi
clrr 0x60
clrr baseline_hi
call touch_init
bcr status 5
bcr status 6
movia 255
movar event
call ui

loop: bcr status 5
bcr status 6
call tick
btrss flags 0
goto scan
goto faulted
scan: call touch_scan
bcr status 5
bcr status 6
btrss flags 0
goto contact
goto faulted
contact: call contact_state
call service
goto loop
faulted: movia 0xf0
movar event
call ui
goto loop

tick: bcr status 5
bcr status 6
movr last_tmr 0
subar tmr 0
movar delta
movr tmr 0
movar last_tmr
movr delta 0
addar elapsed_lo 1
btrsc status carry
incr elapsed_hi 1
movr delta 0
addar stall_lo 1
btrsc status carry
incr stall_hi 1
return

service: movia threshold_high
subar elapsed_hi 0
btrss status carry
return
btrss status z
goto due
movia threshold_low
subar elapsed_lo 0
btrss status carry
return
due: movia threshold_low
subar elapsed_lo 1
btrss status carry
decr elapsed_hi 1
movia threshold_high
subar elapsed_hi 1
call ui
goto service

contact_state: bcr flags 2
movr 0x5c 0
subar 0x60 0
movar delta
btrss status carry
bsr flags 2
movr 0x5d 0
subar baseline_hi 0
btrss status carry
goto released
btrss status z
goto high_difference
btrss flags 2
goto compare_delta
goto released
high_difference: xoria 1
btrss status z
goto far_contact
btrss flags 2
goto far_contact
compare_delta: movia 10
subar delta 0
btrss status carry
goto released
btrsc status z
goto released
far_contact: btrss flags 1
goto not_contact
raw_contact: bcr flags 2
bsr flags 1
movia 1
movar event
return
not_contact: movr filtered 0
andia 15
xoria 1
btrss status z
goto clear_temp
goto raw_contact
clear_temp: bcr flags 2
return
released: bcr flags 1
bcr flags 2
clrr event
movr 0x5c 0
movar 0x60
movr 0x5d 0
movar baseline_hi
return

poll: bsr status 5
bsr status 6
btrss 0x15 6
goto ready
bcr status 5
bcr status 6
call tick
movia stall_high
subar stall_hi 0
btrss status carry
goto poll
btrss status z
goto stalled
movia stall_low
subar stall_lo 0
btrss status carry
goto poll
stalled: bsr flags 0
return
ready: bcr status 5
bcr status 6
clrr stall_lo
clrr stall_hi
bsr status 5
bsr status 6
goto touch_ready
