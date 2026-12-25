# Hyprland 0.57.2 around drags (nest "hypr")
Status tags: [SRC] = read in source tag v0.57.2 (clone in work dir src/), [NEST] = measured in the nest.

## Source findings (2026-12-24)
- [SRC] DataDevice.cpp updateDrag(): wl_data_device.enter is sent with coordinates = surface size / 2, NOT the pointer position. Only a later motion gives real coords.
- [SRC] dropDrag() runs on release of ANY mouse button. Not accepted/received on a live offer -> abortDrag (source: cancelled, target: leave, no drop).
- [SRC] after drop, dndActive() stays true until finish / source destroyed / Escape / new start_drag; meanwhile SeatManager drops all pointer buttons+focus changes.
- [SRC] after drop, dnd focus change (pointer moves to other surface, or our surface unmapped) marks offers m_dead -> receive() ignored (fd closed, EOF 0 bytes). finish() still works on a dead offer.
- [SRC] finish() without accept+receive -> abortDrag instead of completeDrag.
- [SRC] dnd_drop_performed is only sent to the source at finish time, together with dnd_finished.
- [SRC] CWLDataOfferResource dtor on a live offer sends dnd_finished to source but does NOT clear compositor drag state.
- [SRC] setPointerFocus(nullptr) during dnd does not clear dndPointerFocus: no leave when moving to a spot with no surface at all.
- [SRC] X11 source -> Wayland target: handleSelectionXFixesNotify returns early for XdndSelection; no bridge from X11 drags to Wayland.
- [SRC] hl.on has no mouse events (known: window.*, layer.*, input.keyboard.key, ...). hl.is_key_down only takes keysym/keycode.
- [SRC] clients JSON = m_windows vector, bottom -> top z-order for floating.
- [SRC] a session lock during the hold: release bind needs flag `locked`; shortcuts inhibitor: needs `dont_inhibit`; submaps: `submap_universal`.

## Nest measurements (probe.c + t.sh + a.sh... in work dir p/; probe = raw client logging every pointer/dnd event)
- [NEST A] No button held, OVERLAY mapped with region over pointer: window below gets wl_pointer.leave, overlay gets enter. Unmap: window gets enter again; keyboard focus not lost.
- [NEST A2] Pointer outside region: map/unmap causes no events at all on the window below.
- [NEST B/B2/B3] Button held, no dnd: map, move across region, unmap, release: window keeps pointer grab, gets motion + button up; no leave/enter, no kbd events. If released while still mapped, focus only re-evaluates at next motion/unmap.
- [NEST C] dnd running, pointer resting, surface mapped: dnd enter within ~2 ms after the map commit, coords 960,540 = surface centre on 1920x1080 (pointer was at 1200,400). Drop without motion works, never any motion event.
- [NEST D] mapped on press before drag starts: same result.
- [NEST E] input region changed (surface already mapped) under resting pointer: NO enter until the next pointer motion.
- [NEST C-E] drop -> receive -> data -> finish within 1 ms; order: drop + leave arrive BEFORE socket2 anydrop-release.
- [NEST 2a] hovering + unmap / wl_surface.destroy / client _exit: compositor sends leave, window below gets dnd ENTER in <12 ms, drag goes on and drops normally there. No stuck state.
- [NEST 2c] target never accepts: on release target gets leave (NO drop), source gets cancelled, pointer normal again.
- [NEST 2b1/2b2] after DROP without finish: pointer buttons are swallowed desktop-wide (vic + overlay get no button; binds/socket2 still fire). Lasts until finish; unmapping the surface does not help. finish w/o receive -> source "cancelled"; finish after receive -> dnd_drop_performed + dnd_finished. Clicks work immediately after finish.
- [NEST 2b3] drop, unmap surface BEFORE receive: next window gets a zombie dnd ENTER, late receive -> EOF with 0 bytes, finish -> source cancelled = file lost.
- [NEST 2d1/2d2] !!! daemon DIES between DROP and finish: zombie drag moves to the window below (vic gets dnd ENTER), source gets neither finished nor cancelled, mouse buttons dead desktop-wide; persisted across later presses; Escape clears it (source cancelled).
- [NEST 2d3] offer destroyed without finish while surface still under pointer: source gets dnd_finished; sources that then destroy their wl_data_source clear the state.
- [NEST 2e] Escape while hovering: target gets leave, source cancelled, pointer enters normal; Escape key itself is ALSO delivered to the keyboard-focused window. Later release fires only anydrop-release.
- [NEST 2f] releasing the RIGHT button (left still held) performs the drop.
- [NEST 3a] RECOVERY from the zombie: any client may call wl_data_device.start_drag(new source, any wl_surface (unmapped, role-less ok), NULL, serial 0) then wl_data_source.destroy: old drag aborted (source cancelled), new one aborted, clicks work again. No serial check. [3b] with nothing active: harmless leave/enter flicker (~0 ms) on the window under pointer. It would cancel a legitimate running drag.
- [NEST 2g] pointer leaves region between DROP and receive -> late receive gives EOF/0 bytes, finish -> source cancelled.
- [NEST 2h] moving from our region onto a spot with NO surface at all (nest has no wallpaper layer): no dnd leave; release there delivers DROP to us. -> validate last motion coords against own rects, accept(NULL) outside.
- [NEST 5a] layer surface (kbd none) as drag SOURCE from its own button serial works end to end. [5b] unmapping that surface right after start_drag: drag continues and completes normally.
- [NEST 5d/5e] X11 (GTK3 GDK_BACKEND=x11) source: Wayland surfaces (our layer or a window) never see the drag; X11 drops on whatever X11 window lies under that position, even one covered by a Wayland window. X11 -> terminal impossible via wl_data_device.
- [NEST 5g/5h] Wayland source (toplevel AND layer) -> GTK3-X11 window: X side gets drag-motion + leave at drop, but data never requested/received (first look). Same for normal xdg source, so not caused by layer surface. Checking with raw Xlib target (work dir p/xt.c).
- CORRECTION 5g/5h: nest has no keyboard device, Hyprland refuses X11 selection requests without keyboard focus on an X window. With a held virtual keyboard (`nest run hypr wtype -s 3600000 -k F13 &`): Wayland source (toplevel or layer) -> X11 target works (Enter, Position, Drop, SelectionNotify, data 23/21 bytes). Source gets `send` but NO dnd_drop_performed / dnd_finished / cancelled when target is X11.
- [NEST A'/B'/D'] repeated with keyboard: map/unmap of kbd-none layer sends no wl_keyboard leave/enter to the focused window when button not over..; idle over vic: only pointer leave/enter. After dnd drop + unmap keyboard focus goes to window under pointer (srcw leave, vic enter).
- [NEST M1-M3] xdg_popup with grab (menu): map/unmap of kbd-none overlay over it, both while a button is held and idle, sends NO events to the app, popup stays open, no popup_done, overlay gets no enter while grab is active.
- [NEST] gotcha: committing a null buffer on an already-unmapped layer surface = new initial commit -> configure -> client that auto-draws re-maps. Track mapped state.
- [NEST 1a-1j] bind A = log.md press bind {non_consuming}; B = release bind of log.md; F = same with {ignore_mods,non_consuming,transparent,locked,submap_universal,dont_inhibit}.
  CTRL or SHIFT or SUPER held at press: A silent, F fires, B+F release always fire. CTRL pressed during hold: release fires. Submap active: A and B silent, F fires. Submap entered/left during hold: release uses submap at PRESS time (F fires always). Right button click during hold: no extra events for 272.
  SUPER+mouse:272 window drag moved vic 900,100 -> 1000,150 with F present (no interference; app gets no button). resize_on_border: press+release events fire, app gets no button, resize works.
- [NEST 1k] hl.is_key_down("mouse:272") = config error/no value; is_key_down(272/280) false while held; hl.on has no mouse event. -> binds are the only plugin-free way.
- [NEST 1e/1f] (resolve_binds_by_sym on so wtype keys match) consuming key binds K and SUPER+K fired during hold: release binds still fire.
- [NEST 1l/1m] session locked: A and B silent, F fires. Lock DURING hold: B (log.md release bind) is LOST, F release fires. -> release bind needs locked=true.
- [NEST 1n] keyboard-shortcuts-inhibitor active: A, B silent; F (dont_inhibit) fires.
- [NEST 1o] fullscreen + locked pointer: binds fire; full-region OVERLAY mapped/unmapped while held: lock kept, no events to app. [1p] SAME WITHOUT a held button: pointer lock is BROKEN (unlocked + leave), re-locked after unmap (persistent lock). -> never map with no button held.
- [NEST 2z] session lock while dnd hovers our surface: release still delivers DROP to us.
- [NEST H1-H4] omarchy titlebars.so (hyprbars, bar_part_of_window=true, height 30): press/drag on a title bar fires NONE of our binds (plugin cancels event); title bar drag moved window normally. Press on client + release on bar: both fire. Title bar is OUTSIDE at/size (drawn from at.y-30 to at.y). dnd dropped on a title bar goes to the window's client with negative y.
- [NEST 4] rule p/vis.py (z-order from clients array) vs real pointer focus on random points: 3 overlapping floating + 2 tiled 25/25, after raising 25/25, pinned 20/20, maximized 20/20, fullscreen 20/20, special open 4/4 + 16 "none", 0 mismatches. clients array = bottom->top (click raise moves entry to the end); focusHistoryID is NOT z-order. Windows hidden behind maximized/fullscreen have "visible": false, "allowedOverFullscreen": false.
- [NEST 4s] special workspace open: windows of the normal workspace under it get no pointer enter although drawn; only the special window does (input:special_fallthrough=false).
- [NEST 4g] inactive group tab: hidden=FALSE, visible=false, acceptsInput=false. Window on an inactive workspace: visible=TRUE. -> need visible && workspace shown.
- [NEST 6] scale 1.6 at 0,0 (layer configure 1200x675) + second monitor scale 1 at 1200,100 (configure 1600x1000): pointer global 1505,453 -> layer-local 305,353 exactly. local = global - monitor.x/y, all logical; monitors width/height are physical (divide by scale). Drag crossing monitors: leave on ovA, enter on ovB.
- [NEST 3c] OVERLAY surface unmapped but kept (after having been mapped): gone from `hyprctl layers`, yet monitors.solitaryBlockedBy still has "OVERLAYS" (not there before first map) -> blocks direct scanout/tearing. [SRC] destroying the layer_surface removes it from the list (not re-measured).
- [NEST T] TOP layer: dnd inside region -> layer, outside -> window below, back and forth. [T2] newly mapped TOP layer also gets pointer above an existing fullscreen window (layers:allow_new_top_layers_over_existing_fullscreen default).
STATUS: all questions answered, nest down, report handed back 2026-12-24. Not determined: hyprbars button click in isolation (H1 press on the bar body only), special_fallthrough=true, monitor transforms, animations enabled.
