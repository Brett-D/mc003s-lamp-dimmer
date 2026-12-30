; Full lamp candidate: stock ISR, radio, EEPROM and dimmer routines remain unchanged.
.equ status 3
.equ z 2
.equ carry 0
.equ port 5
.equ inten 0x0b
.equ intf 0x0c
.equ tmr 1
.equ tc 0x12
.equ filtered 0x3c
.equ level 0x40
.equ edge_count 0x50
.equ event 0x61
.equ request 0x62
.equ observed 0x64
; Stock boot clears through 0x50. The eight-byte FIFO occupies 0x47..0x4e.
.equ sequence 0x4f
.equ elapsed_lo 0x6c
.equ elapsed_hi 0x6d
.equ last_tmr 0x6e
.equ flags 0x6f
.equ saved_w 0x7c
.equ saved_status 0x7d
.equ baseline_low 0x7f
.equ baseline_high 0x41
.equ press_delta 97
.equ hold_delta 49
.equ ui 0x751
.equ service_ui 0
.equ stock_dimmer 0x194
.equ stock_off 0x1ba
.equ touch_ready 0x238
.equ poll_return 0x233
.equ indication_return 0x504
.equ init_return 0x3d3
.equ scheduler_continue 0x3df
.equ scheduler_skip 0x3f6
.equ touch_return 0x3e3
.equ threshold_low 0xe2
.equ threshold_high 4

init: call save
bcr status 5
bcr status 6
clrr filtered
clrr elapsed_lo
clrr elapsed_hi
clrr flags
clrr baseline_low
clrr 0x67
clrr last_tmr
movia 255
movar event
call ui
call restore
goto init_return

scheduler: call save
bcr status 5
bcr status 6
call edge_sample
call tick
btrss flags 0
goto scheduler_live
goto faulted
scheduler_live: call observe
call service
goto scheduler_done
observe: movr 0x39 0
subar sequence 0
btrsc status z
return
movr 0x39 0
movar sequence
movr level 0
btrsc status z
goto observe_level
movr 0x26 0
iorar 0x27 0
btrsc status z
return
movia 20
subar level 0
movia 20
btrsc status carry
observe_level: movr level 0
movar observed
movia 2
movar event
call ui
call guard
btrss flags 1
return
movia 1
movar event
return
scheduler_done: call restore
btrss 0x7a 2
goto scheduler_skip
goto scheduler_continue

; Like stock 033F, clear RP1 before saving context. The PA2 sender can
; return in bank 2, but the scheduler and channel hop require bank 0.
touch: bcr status 6
call save
bcr status 5
btrsc flags 3
goto touch_fault
clrr 0x2a
clrr 0x2b
call contact_state
touch_fault: call restore
goto touch_return

save: movar saved_w
swapr status 0
movar saved_status
return
restore: swapr saved_status 0
movar status
swapr saved_w 1
swapr saved_w 0
return

tick: movr last_tmr 0
subar tmr 0
addar last_tmr 1
btrsc status carry
addia 124
addar elapsed_lo 1
btrsc status carry
incr elapsed_hi 1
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
call service_ui
call apply
call edge_watchdog
goto service

apply: movr request 0
btrsc status z
goto off
subar level 0
btrss status z
goto changed
movr 0x26 0
iorar 0x27 0
btrss status z
goto guard
changed: movr request 0
movar level
call stock_dimmer
goto guard
; A completed dark pairing leaves a stock level of 35 but no timer.
; Do not erase that state or turn it into a request.
off: movr 0x26 0
iorar 0x27 0
btrss status z
call stock_off
guard: clrr event
movr request 0
btrsc status z
goto guard_off
bsr inten 2
return
guard_off: btrss flags 0
bcr inten 2
bcr tc 7
bcr port 3
bcr intf 3
return

edge_sample: bsr status 5
swapr 1 0
bcr status 5
xorar flags 0
andia 4
btrsc status z
return
xorar flags 1
btrsc flags 3
return
btrss flags 0
goto edge_normal
movia 3
subar elapsed_hi 0
btrss status carry
goto edge_too_close
btrss status z
goto gap_ok
btrss elapsed_lo 7
goto edge_too_close
gap_ok:
decrsz edge_count 1
goto edge_reset
bcr flags 0
clrr elapsed_hi
btrss 0x68 5
movr 0x63 0
btrss 0x68 5
movar request
bcr 0x68 5
edge_normal: clrr edge_count
return
edge_too_close: movia 3
movar edge_count
edge_reset: clrr elapsed_lo
clrr elapsed_hi
return

edge_watchdog: movr request 0
btrsc status z
return
incr edge_count 1
btrss edge_count 2
return
bsr flags 0
decr edge_count 1
clrr request
goto apply

faulted: movia 6
subar elapsed_hi 0
btrss status carry
goto fault_ui
movia 3
movar edge_count
fault_ui: movia 0xf0
movar event
call ui
call apply
goto scheduler_done

contact_state: movr baseline_high 0
subar 0x5d 0
btrss status z
goto high_difference
movr 0x5c 0
subar baseline_low 0
movar event
btrss status carry
goto released
goto compare_delta
high_difference: btrsc status carry
goto released
xoria 255
btrss status z
goto far_contact
movr 0x5c 0
subar baseline_low 0
movar event
btrss status carry
goto compare_delta
goto far_contact
; Require the factory filter and a real approach before latching a hold.
; A smaller return threshold keeps a continuous hold through filter drift.
compare_delta: movia hold_delta
btrss flags 1
movia press_delta
subar event 0
btrss status carry
goto release_candidate
far_contact: btrsc flags 1
goto contact
btrss filtered 0
goto clear_event
contact: btrsc flags 0
bsr 0x68 5
bsr flags 1
movia 1
movar event
return
release_candidate: btrss flags 1
goto clear_event
released: bcr flags 1
movr 0x5c 0
movar baseline_low
movr 0x5d 0
movar baseline_high
clear_event: clrr event
return

poll: bcr status 5
bcr status 6
btrsc flags 3
return
movar saved_w
call tick
movr saved_w 0
incr 0x2a 1
btrss status z
goto poll_done
incr 0x2b 1
btrss 0x2b 4
goto poll_done
bcr inten 2
bsr flags 0
bsr flags 3
goto guard_off
poll_done: bsr status 5
goto poll_return
