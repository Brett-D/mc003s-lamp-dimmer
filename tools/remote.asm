; Receiver-only extension in the retired stock local-touch handler.
; 018B has already committed a distinct sequence after identity checks.
.equ status 3
.equ z 2
.equ seq 0x39
.equ level 0x40
.equ release_ticks 0x43
.equ seen 0x4f
.equ request 0x62
.equ memory 0x63
.equ flags 0x6f
.equ ui 0
.equ clear_timers 0

accepted: movr 0x47 0
xoria 0xdd
btrss status z
goto other
movr 0x4d 0
xoria 0x49
btrsc status z
goto button
other: clrr release_ticks
goto 0x1de

; U10 can follow EE with DD/49 at the next sequence, modulo 256.
; A lost release advances the sequence, so do not discard a later click.
button: movr release_ticks 0
btrsc status z
goto toggle
clrr release_ticks
incr seen 0
xorar seq 0
btrss status z
goto toggle
movr seq 0
movar seen
return

toggle: btrsc flags 0
bsr 0x68 5
btrsc flags 0
goto 0x1ba
movr request 0
btrss status z
goto 0x1ba
movr memory 0
movar level
goto 0x194

; The six stock feedback intervals already occupy about 0.65 s.
; Preserve pre-pairing power and recall memory, not the feedback level.
paired: movar level
movr seq 0
movar seen
movia 155
movar release_ticks
call clear_timers
clrr 0x65
clrr 0x66
clrr 0x67
movr request 0
btrsc status z
goto 0x504
movar level
call 0x194
goto 0x504

service_ui: movr release_ticks 0
btrss status z
decr release_ticks 1
goto ui
