# Chromium 159 tab dragging: thresholds, reorder math, animation and Windows rules

_Pinned to Chromium commit [`d5259508ce2741a8a95a777bc5322901f84ffbf2`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2) (Chrome 159, `159.0.8154.113`)._ All line links below refer to that exact revision.

**Scope:** Windows desktop (Aura/Win32), horizontal tab strip, normal browser window. Coordinates and sizes are DIPs. RTL is handled by mirroring the x coordinate (`GetMirroredXInView`) before the horizontal math, so the formulas below apply in both directions.

**Evidence status:** directly from Chromium source at the pinned revision. No Chromium binary was needed and no behavior below is inferred from an older Chromium version.

---

## 1. Constants at a glance

| Item | Exact value | Source |
| --- | --- | --- |
| Drag start threshold | Euclidean distance **strictly greater than 10 DIP** from mouse-down point, in screen coordinates | [`tab_drag_controller.cc:1062-1070`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1062) |
| Horizontal reorder gate | `abs(current_gesture_x - last_reorder_x) > round(tab_at(to_index).width() / standard_tab_width * 16)` DIPs | [`dragging_tabs_session.cc:89-104`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#89) |
| Base reorder threshold | **16 DIP**; at the standard 256-DIP tab width this is `round(256/256 * 16) = 16` DIP | [`dragging_tabs_session.cc:89-94`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#89) |
| Standard tab width | **256 DIP** = `kTabWidth 232 + 2 * GetBottomExtensionWidth(12)` | [`tab_style.cc:27-47`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#27), [`tab_style.cc:97-107`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#97) |
| Tab overlap | **18 DIP** = `2*12 - (2 separator width + 2*2 margins)` | [`tab_style.cc:122-131`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#122), [`tab_style.cc:109-114`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#109) |
| Vertical hit/magnetism zone for a tab strip | **15 DIP above and below**, inclusive | [`tab_drag_controller.cc:397-400`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#397), [`tab_drag_controller.cc:1470-1486`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1470) |
| Dragged-view settle after drop | **200 ms**, **EASE_OUT**, `1 - (1 - t)^2` | [`bounds_animator.h:205-207`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/bounds_animator.h#205), [`tween.cc:71-72`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#71) |
| Non-dragged tabs sliding to new layout | **200 ms** nominal, **EASE_IN_OUT**; 0 when `RichAnimationDuration()` is 0 | [`tab_collection_animating_layout_manager.cc:142-144`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/tab_collection_animating_layout_manager.cc#142), [`tween.cc:42-45`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#42) |
| New-window edge inset | **10 DIP** (`kMaximizedWindowInset`) | [`tab_drag_controller.cc:125-129`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#125) |
| Bring target window to front delay while dragging a window | **750 ms** | [`tab_drag_controller.cc:1132-1135`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1132) |

---

## 2. From press to drag start: the exact 10-DIP threshold

### 2.1 Press creates a controller, but does not start dragging

1. `Tab::OnMousePressed` accepts a left-button press, or a right-button press with `ui::EF_FROM_TOUCH`. It applies the click/Ctrl/Shift selection rules first, then calls `controller_->MaybeStartDrag(this, cloned_event, original_selection)` unless the tab is closing: [`tab.cc:734-775`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.cc#734).
   - Plain click on an unselected tab selects it at press time (`tab.cc:764-766`).
   - Ctrl toggles selection; if that deselects the pressed tab, the press returns `false` and no drag is created (`tab.cc:757-763`).
   - Shift extends selection (`tab.cc:750-756`).
   - Touch drag is initiated from `kGestureTapDown` in `Tab::OnGestureEvent` (`tab.cc:863-897`), with `EventSourceFromEvent` mapping gesture events to `DragEventSource::kTouch` and mouse events to `kMouse` ([`tab_strip.cc:119-122`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#119)).

2. `TabStrip::MaybeStartDrag` refuses to create a controller if the tab strip is animating or `controller_->HasAvailableDragActions() == 0` ([`tab_strip.cc:1976-2012`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#1976); the animation guard uses `IsAnimatingInTabStrip()` at `tab_strip.cc:1727-1729`). This also blocks a new drag while a previous drag's drop-settle animation is still running.

3. `TabStrip::TabDragContextImpl::MaybeStartDrag` builds the dragged view set, creates `TabDragController`, and calls `Init(...)` ([`tab_strip.cc:269-359`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#269)). `Init` stores the press point, the cursor-to-tab size ratio, and installs the Esc/mouse-release `EventTracker` ([`tab_drag_controller.cc:445-631`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#445), especially `483-486`, `570-588`). The controller starts in `DragState::kNotStarted` ([`tab_drag_controller.h:245-248`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.h#245), [`tab_drag_controller.h:594`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.h#594)).

### 2.2 Exact start test

`TabDragController::Drag(point_in_screen)` calls `CanStartDrag` while the state is `kNotStarted`:

```cpp
static const int kMinimumDragDistance = 10;
int x_offset = abs(point_in_screen.x() - start_point_in_screen_.x());
int y_offset = abs(point_in_screen.y() - start_point_in_screen_.y());
return sqrt(pow(static_cast<float>(x_offset), 2) +
            pow(static_cast<float>(y_offset), 2)) > kMinimumDragDistance;
```

— [`tab_drag_controller.cc:1062-1070`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1062), called from [`tab_drag_controller.cc:796-799`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#796).

Consequences:

- It is a **circle of radius 10 DIP** around the press point, **not** an axis-aligned threshold: horizontal, vertical, and diagonal motion all count.
- The comparison is **strict `>`**: exactly 10.0 DIP does not start a drag; more than 10.0 DIP does.
- The press point is captured in screen coordinates in `Init` (`start_point_in_screen_`, `tab_drag_controller.cc:483-486`); `ContinueDrag` converts the event location to screen coordinates before calling `Drag` (`tab_strip.cc:361-378`).
- Before this test passes, only selection has happened; dragged-view bounds, dragging state, and animations have not changed.
- If the pointer is released before the threshold, `EndDrag(kComplete)` runs while `previous_state == kNotStarted`, and `EndDragImpl` deliberately skips both `CompleteDrag` and `RevertDrag` ([`tab_drag_controller.cc:2141-2145`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2141), [`tab_drag_controller.cc:2182-2190`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2182)).

### 2.3 What starts when the threshold is crossed

`Drag()` runs this sequence ([`tab_drag_controller.cc:796-853`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#796)):

1. If `GetViewsMatchingDraggedContents(source_context_)` is empty, cancel.
2. `SaveFocus()`.
3. `StartDrag()`: attaches to the source context and records `drag_start_time_` ([`tab_drag_controller.cc:1488-1505`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1488)).
4. **If every tab in the strip is being dragged, or the focused-group header is being dragged:** go straight to `RunMoveLoop(...)` to drag the browser window ([`tab_drag_controller.cc:818-847`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#818)). This is not a reorder.
5. Otherwise set `current_state_ = kDraggingTabs` and call `StartDraggingTabsSession(true, point_in_screen)` ([`tab_drag_controller.cc:849-850`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#849)). The `DraggingTabsSession` constructor immediately calls `MoveAttachedImpl(start_point, /*just_attached=*/true)` ([`dragging_tabs_session.cc:41-58`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#41)), so the first reorder evaluation happens at the start point, not after an additional 16-DIP move.

`TabStrip::TabDragContextImpl::StartedDragging` reparents every dragged slot view from the tab container into the `TabDragContext` and marks `set_dragging(true)` ([`tab_strip.cc:664-720`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#664)).

---

## 3. What is dragged

`TabStrip::TabDragContextImpl::MaybeStartDrag` builds `dragging_views` as follows ([`tab_strip.cc:269-323`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#269)):

- **Group header pressed:** the header itself plus every tab in that group (in model order). The entire group is dragged.
- **Tab pressed:** all selected tabs, in model order. If every tab of a tab group is selected, the group header is inserted into the list before that group's first tab.
- Mixed selected/unselected tabs are therefore allowed; the source selection can contain gaps.
- The selection model passed to `Init` is the original selection only when the dragged set differs from it; it is used to restore selection on cancel/revert ([`tab_drag_controller.cc:589`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#589), [`tab_drag_controller.cc:2295-2307`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2295)).

Pinned and unpinned selected tabs are moved separately by the model: pinned selected tabs stay in the pinned prefix and unpinned selected tabs stay after it ([`tab_strip_model.cc:1178-1204`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_strip_model.cc#1178)). Pinned tabs are never assigned to a group during the drag (`dragging_tabs_session.cc:220-230`).

---

## 4. Dragged cluster geometry and the exact reorder gate

### 4.1 Cursor offset and cluster bounds

On press, `Init` records the cursor position inside the source tab as ratios (`tab_drag_controller.cc:578-588`):

```text
ratio.x = source_view->GetMirroredXInView(offset_from_source_view.x()) / source_view->width()
ratio.y = offset_from_source_view.y() / source_view->height()
```

`DraggingTabsSession` converts that into the pixel offset of the cursor from the left edge of the dragged cluster ([`dragging_tabs_session.cc:25-37`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#25)):

```text
mouse_offset =
    GetSizeNeededForViews(all attached views up to and including source)
    - source_view.width()
    + ClampRound(ratio.x * source_view.width())
```

where `GetSizeNeededForViews(views) = sum(view.width) - tab_overlap * (views.size - 1)` ([`tab_strip.cc:1270-1279`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#1270)).

The cluster's top-left point is clamped so it cannot leave the drag area ([`dragging_tabs_session.cc:329-344`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#329)):

```text
x = GetMirroredXInView(point_in_attached_context.x()) - mouse_offset
max_x = max(0, GetTabDragAreaWidth() - GetSizeNeededForViews(attached_views))
dragged_view_point = (clamp(x, 0, max_x), 0)
```

`GetTabDragAreaWidth()` is `max(tab_container->GetAvailableWidthForTabContainer(), tab_strip->width())`, so the allowable x range covers the full available tab region when the strip is not scrollable, or the full tab-strip width when it is scrollable ([`tab_strip.cc:536-549`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#536)).

Each dragged view's along-strip layout is ([`tab_strip.cc:619-634`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#619)):

```text
offset_y = max(0, drag_context.height() - view.height())
x = 0, then each next x += view.width() - tab_overlap
bounds[i] = (x, offset_y, view.width(), view.height())
```

The hit rectangle used for insertion is the whole dragged cluster ([`dragging_tabs_session.cc:167-183`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#167)):

```text
all_bounds = CalculateBoundsForDraggedViews(attached_views)
total_width = all_bounds.back().right() - all_bounds.front().x()
dragged_bounds = (dragged_view_point.x, dragged_view_point.y, total_width, source_view.height)
```

Using the standard tab width for the threshold: `TabStyle::GetStandardWidth(false)` is `232 + 2*12 = 256` DIP ([`tab_style.cc:27-47`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#27)). `base::ClampRound` applies, so for a 256-DIP tab the threshold is exactly `16` DIP.

### 4.2 Reorder gate

`DraggingTabsSession::MoveAttachedImpl` computes `to_index` from the current dragged bounds, then the threshold ([`dragging_tabs_session.cc:66-104`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#66)):

```cpp
constexpr int kHorizontalMoveThreshold = 16;  // DIPs.
const int threshold = base::ClampRound(
    static_cast<double>(
        drag_position_delegate_->GetTabAt(to_index)->bounds().width()) /
    TabStyle::Get()->GetStandardWidth(/*is_split=*/false) *
    kHorizontalMoveThreshold);
```

A model move is attempted only if one of these is true (`dragging_tabs_session.cc:96-104`):

```text
just_attached
|| abs(point_in_attached_context.x() - last_move_attached_context_loc_) > threshold
|| (initial_move_ && !AreTabsConsecutive())
```

Exact details:

- The comparison is **strict `>`** and uses the **cursor x in the attached context**, not the dragged cluster's x (`point_in_attached_context`, `dragging_tabs_session.cc:80-82, 101-104`). `last_move_attached_context_loc_` is initialized from the press point converted to the attached context (`dragging_tabs_session.cc:52-55`).
- `just_attached` is true only for the constructor's first `MoveAttachedImpl(..., true)` call (`dragging_tabs_session.cc:57`). Thus the first evaluation always gets to attempt a model move.
- `initial_move_` is true for the first session call, so a non-consecutive multi-tab selection reorders regardless of the 16-DIP threshold (`dragging_tabs_session.cc:101-104`). `AreTabsConsecutive()` returns false when consecutive entries in the dragged data have source model indices that are not `previous + 1` ([`dragging_tabs_session.cc:185-197`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#185)). `initial_move_` is cleared at the end of the call (`dragging_tabs_session.cc:164`).
- `last_move_attached_context_loc_` is updated **only if the model actually changed** (`index_of_last_item != attached_model->GetIndexOfWebContents(last_contents)`, `dragging_tabs_session.cc:143-149`). If a move is a no-op (the code explicitly cites pinned tabs), the old anchor stays and the next mouse move is tested against it.
- The threshold scale factor is the width of `GetTabAt(to_index)` (the tab at the proposed insertion point) divided by 256. For a 128-DIP tab it is `round(128/256*16) = 8` DIP; for a 64-DIP tab it is 4 DIP.
- A move is performed with:
  - `MoveGroupTo(group, to_index)` when dragging a group header (`dragging_tabs_session.cc:135-137`), or
  - `MoveSelectedTabsTo(to_index, CalculateGroupForDraggedTabs(to_index))` otherwise (`dragging_tabs_session.cc:138-141`).

On every mouse move, whether or not the model moved, `LayoutDraggedViewsAt` repositions the dragged views at `dragged_view_point` ([`dragging_tabs_session.cc:152-155`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#152)).

---

## 5. Insertion-index ("hit") calculation for reordering

`TabStrip::TabDragContextImpl::GetInsertionIndexForDraggedBounds` is the authoritative function ([`tab_strip.cc:560-617`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#560)).

### 5.1 Top-level rules

1. If the strip has no tabs, return `0`.
2. Find `first_dragged_tab_model_index`: the first dragged view that is a tab (a group header is skipped). `can_insert_into_groups` is true only if **every** dragged view is a tab; dragging a group header sets it false.
3. If the strip is in focus mode and the first dragged tab is not pinned:
   - if `!can_insert_into_groups`, return `first_dragged_tab_model_index` (stay where you are);
   - otherwise calculate the index and clamp it to the focused group's range, `[group_range.start(), max(group_range.start(), group_range.end() - num_dragged_tabs)]`.
4. Calculate the index with `CalculateInsertionIndex(...)`.
5. Clamp to the visible region: `last_insertion_point = last_visible_tab ? last_visible_index + 1 : 0; last_insertion_point = max(0, last_insertion_point - num_dragged_tabs); return min(index, last_insertion_point)`.

### 5.2 `CalculateInsertionIndex`: minimize distance to a candidate slot

Exact algorithm in [`tab_strip.cc:986-1049`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#986):

```text
min_distance = INT_MAX
for candidate_index = 0 .. GetTabCount():
    if !IsValidInsertionIndex(candidate_index, first_dragged_tab_index,
                               num_dragged_tabs, can_insert_into_groups):
        continue
    left_ideal_x = CalculateIdealX(candidate_index, first_dragged_tab_index, dragged_bounds)
    left_distance = abs(dragged_bounds.x - left_ideal_x)
    right_ideal_x = left_ideal_x + (can_insert_into_groups
        ? CalculateIdealXAdjustmentIfAddedToGroup(candidate_index) : 0)
    right_distance = abs(dragged_bounds.x - right_ideal_x)
    distance = min(left_distance, right_distance)
    if distance < min_distance:       // strict <: first/smallest candidate wins ties
        min_distance = distance
        min_distance_index = candidate_index
if min_distance_index > first_dragged_tab_index:
    min_distance_index -= num_dragged_tabs
return min_distance_index
```

Only the **left edge** `dragged_bounds.x()` is compared against the ideal left edge of a candidate slot.

`CalculateIdealX` ([`tab_strip.cc:1103-1125`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#1103)):

- `candidate_index == 0` → `0`.
- Otherwise start with `tab_container_->GetIdealBounds(candidate_index - 1).right()`.
- If `candidate_index - 1 > first_dragged_tab_index`, subtract `dragged_bounds.width() - tab_overlap` because removing the dragged tabs shifts the candidate's ideal position.
- Return that minus `tab_overlap`.

`CalculateIdealXAdjustmentIfAddedToGroup` ([`tab_strip.cc:1130-1152`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#1130)) returns the group header width minus one tab overlap when the candidate index is the first tab of a non-collapsed group with a different/absent left group; otherwise 0. This lets the algorithm choose the best of "just before the header" or "inside the group, after the header".

### 5.3 Valid insertion indices

`IsValidInsertionIndex` ([`tab_strip.cc:1052-1097`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#1052)) rejects:

- a candidate strictly inside the dragged range: `candidate_index > first_dragged_tab_index && candidate_index <= first_dragged_tab_index + num_dragged_tabs` (except index 0, which always returns true);
- insertion into the middle of a tab group (`left_tab->group() == right_tab->group()` and both have a group) when `!can_insert_into_groups` (e.g. dragging a group header into another group);
- insertion into a collapsed group (`IsGroupCollapsed(left_group)`);
- insertion between the two tabs of the same split view (`left_tab->split() == right_tab->split()`).

### 5.4 Group membership after a normal tab move

When a normal tab selection (not a group header) is moved, `CalculateGroupForDraggedTabs(to_index)` decides whether the dragged tabs join a group ([`dragging_tabs_session.cc:199-327`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc#199)):

1. Dragging a group header always returns `nullopt` (do not merge one dragged group into another).
2. Use `GetAdjacentTabsAfterSelectedMove(...)` to get the proposed left and right adjacent tabs and `GetCurrentGroup()` of the first selected unpinned tab.
3. If no selected tab is unpinned → `nullopt`.
4. If focus mode is active → the focused group.
5. If left and right adjacent groups are equal (including both absent) → that group.
6. Otherwise ("leaning" between two different groups):
   - `buffer = left_most_selected_tab->width() / 4`;
   - `tab_left_inset = TabStyle::Get()->GetTabOverlap() / 2` (9 DIP at current constants);
   - `left_edge = (left adjacent exists ? left_adjacent.right() - tab_left_inset : tab_left_inset)`;
   - if the left group exists and equals the current group, `left_edge += buffer`; if the right group exists and equals the current group and `left_edge > tab_left_inset`, `left_edge -= buffer` (the "sticky" current-group polish);
   - `left_most_selected_x = left_most_selected_tab->x() + tab_left_inset`;
   - if the left group exists and is not collapsed:
     - if the last selected tab's right edge is at or beyond `TabDragAreaEndX()`, return `nullopt` (lets the tabs leave a group at the right edge of a full strip);
     - if `left_most_selected_x <= left_edge - buffer`, return the left group;
   - if `left_most_selected_x >= left_edge + buffer` and the right group exists and is not collapsed, return the right group;
   - otherwise return `nullopt`.

---

## 6. Animations: two distinct systems

Chromium 159 does **not** animate the dragged tabs and the stationary tabs with the same curve.

### 6.1 Dragged views: `views::BoundsAnimator`, 200 ms, EASE_OUT

The tab drag context owns a `views::BoundsAnimator bounds_animator_` ([`tab_strip.cc:1158-1161`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#1158)). It is default-constructed with `use_transforms = false` (`tab_strip.cc:157`), and no `SetAnimationDuration` override exists in the tab-strip code. Therefore the defaults in `BoundsAnimator` apply:

```cpp
base::TimeDelta animation_duration_ = base::Milliseconds(200);
gfx::Tween::Type tween_type_ = gfx::Tween::EASE_OUT;
```

— [`bounds_animator.h:205-207`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/bounds_animator.h#205). `CreateAnimation()` does `SetSlideDuration(animation_duration_)` and `SetTweenType(tween_type_)` ([`bounds_animator.cc:202-208`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/bounds_animator.cc#202)).

Exact EASE_OUT curve ([`tween.cc:31-72`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#31)):

```text
eased(t) = 1 - (1 - t)^2
```

`SlideAnimation::AnimateToState` applies the tween to the linear state before `BoundsAnimator::AnimationProgressed` interpolates each rectangle coordinate ([`slide_animation.cc:75-87`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/slide_animation.cc#75), [`bounds_animator.cc:304-333`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/bounds_animator.cc#304)). `gfx::Tween::RectValueBetween` rounds each edge with `ClampFloor(0.5 + start + (target - start) * value)` ([`tween.cc:276-315`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#276)).

Where this animator is used for drag:

- **At initial drag of a non-consecutive multi-selection:** `LayoutDraggedViewsAt` uses `bounds_animator_.SetTargetBounds(view, new_bounds)` when either the view is already animating, or `initial_drag` is true and the view is not at its consecutive model index relative to the source view (`tab_strip.cc:780-835`, especially `794-824` and `830-834`). Tabs already animating are retargeted, not restarted.
- **On drop:** `StoppedDragging` animates every dragged child to its ideal bounds with this animator (`tab_strip.cc:749-777`). This is the drop-settle animation.

`BoundsAnimator` uses a 60-fps `LinearAnimation` by default (`kDefaultFrameRate = 60`; timer interval `1000000 / frame_rate` µs, clamped to at least 10000 µs = 16,666 µs at 60 fps) ([`linear_animation.cc:21-39`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/linear_animation.cc#21)).

### 6.2 Stationary tabs: `TabCollectionAnimatingLayoutManager`, 200 ms, EASE_IN_OUT

The remaining tabs in the tab strip are laid out by `TabCollectionAnimatingLayoutManager` (the horizontal `UnpinnedTabContainerView` installs it at [`unpinned_tab_container_view.cc:165-174`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/unpinned_tab_container_view.cc#165)). Its shared animation coordinator is configured as:

```cpp
animation_.SetSlideDuration(
    gfx::Animation::RichAnimationDuration(base::Milliseconds(200)));
animation_.SetTweenType(gfx::Tween::EASE_IN_OUT);
```

— [`tab_collection_animating_layout_manager.cc:139-145`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/tab_collection_animating_layout_manager.cc#139) and again on a fresh animation reset at [`tab_collection_animating_layout_manager.cc:197-200`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/tab_collection_animating_layout_manager.cc#197).

EASE_IN_OUT is the quadratic-in/out curve ([`tween.cc:42-45`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#42)):

```text
t < 0.5:   (2t)^2 / 2       = 2t^2
t >= 0.5:  1 - (2(t-1))^2 / 2 = 1 - 2(1-t)^2
```

Why it runs during a drag: `UnpinnedTabContainerView::ShouldAnimateLayout` delegates to `TabStripCollectionController::ShouldAnimateLayout` ([`unpinned_tab_container_view.cc:422-427`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/unpinned_tab_container_view.cc#422)); that function returns true while `drag_handler_->IsDragging()` is true (and not restoring, not in detached-drag range, not in a focus transition) ([`tab_strip_collection_controller.cc:1141-1156`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/tab_strip_collection_controller.cc#1141)). `RecalculateTarget` then updates the target layout and starts/updates the coordinator ([`tab_collection_animating_layout_manager.cc:663-699`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/tab_collection_animating_layout_manager.cc#663)); `UpdateCurrentLayout` interpolates at `animation_coordinator_->GetCurrentProgress()` (`tab_collection_animating_layout_manager.cc:578-582, 812-864`).

Re-targeting details (`tab_collection_animating_layout_manager.cc:169-215`):

- If no manager is animating, or the current animation offset is **> 0.8** (`kResetAnimationThreshold`), it resets to 0 and starts a fresh 200 ms animation.
- If it is still early (offset <= 0.8), it rebaselines the starting layout at the current offset and keeps the running animation, so rapid reorder targets do not each restart a full 200 ms animation.
- Dragged views themselves are always placed at target bounds by this manager (`IsViewDragging`, lines `850-858`); their motion is handled by `TabDragContext`/`BoundsAnimator`.

Duration disabling: `gfx::Animation::RichAnimationDuration(duration)` returns `Duration` only when `ShouldRenderRichAnimation()` is true, otherwise `0` ([`animation.cc:107-116`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/animation.cc#107)). On Windows the rich-animation decision reads `SPI_GETCLIENTAREAANIMATION` and treats "animations off" as reduced motion ([`animation_win.cc:19-49`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/animation_win.cc#19)). No equivalent `RichAnimationDuration` call is made for the tab-drag `BoundsAnimator` in `TabStrip`; its default is the raw 200 ms, scaled only by `ScopedAnimationDurationScaleMode::duration_multiplier()` (default 1.0) in `LinearAnimation::GetDuration` ([`linear_animation.cc:102-105`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/linear_animation.cc#102), [`scoped_animation_duration_scale_mode.cc:52-53`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/scoped_animation_duration_scale_mode.cc#52)).

---

## 7. Drop / settle behavior

### 7.1 Normal mouse release

1. `TabStrip::TabDragContextImpl::OnMouseReleased` calls `EndDrag(EndDragReason::kComplete)` ([`tab_strip.cc:191-202`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#191)); `Tab::OnMouseReleased` does the same through the tab controller ([`tab.cc:784-796`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.cc#784)).
2. `EndDrag` calls `EndDragImpl(EndDragType::kNormal)` for `kComplete` ([`tab_drag_controller.cc:856-918`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#856)).
3. `EndDragImpl` calls `CompleteDrag()` (`tab_drag_controller.cc:2155-2183`), which eventually calls `OnContextStoppedDragging()` at `tab_drag_controller.cc:2654`.
4. `OnContextStoppedDragging()` calls `attached_context_->StoppedDragging()` (`tab_drag_controller.cc:3364-3367`).
5. `TabStrip::TabDragContextImpl::StoppedDragging` computes each dragged view's ideal bounds and calls:

   ```cpp
   bounds_animator_.AnimateViewTo(
       slot_view, ideal_bounds,
       std::make_unique<ResetDraggingStateDelegate>(
           *tab_strip_->tab_container_, *slot_view));
   ```

   — [`tab_strip.cc:728-778`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#728).

6. That `AnimateViewTo` uses the default 200 ms EASE_OUT. While it runs, `ResetDraggingStateDelegate` marks the view animating (`set_animating(true)`) and forwards progress to the tab container. On `AnimationEnded` — and also on `AnimationCanceled` — it marks the view not animating and not dragging, then calls `tab_container_->ReturnTabSlotView(...)` ([`tab_strip.cc:928-959`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#928)). `AnimationCanceled` is deliberately handled identically to `AnimationEnded`.
7. A new drag is not created during this settle: `TabStrip::MaybeStartDrag` returns early because `IsAnimatingDragEnd()` is true while `bounds_animator_.IsAnimating()` after the controller is gone ([`tab_strip.cc:513-518`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#513), [`tab_strip.cc:1727-1729`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#1727)).

If the drop target is a custom `TabDragTarget` with `CanDropTab()`, `CompleteDrag` delegates and returns early before the normal `OnContextStoppedDragging` path ([`tab_drag_controller.cc:2616-2631`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2616)); this is not the normal horizontal tab strip.

### 7.2 Cancel / revert

The `EndDragReason` → `EndDragType` mapping is in `TabDragController::EndDrag` ([`tab_drag_controller.cc:856-918`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#856)):

```cpp
EndDragImpl(reason != EndDragReason::kComplete && source_context_
                 ? EndDragType::kCanceled
                 : EndDragType::kNormal);
```

`EndDragImpl(kCanceled)` calls `RevertDrag()` (`tab_drag_controller.cc:2155-2157`). `RevertDrag()` ([`tab_drag_controller.cc:2215-2313`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2215)):

- Restores tabs, groups and splits to their original indices. In the same tab strip, a normal tab uses `MoveWebContentsAt` (`tab_drag_controller.cc:2498-2508`), a dragged group uses `MoveGroupTo` (`tab_drag_controller.cc:2440-2441`), and a dragged split uses `MoveSplitTo` (`tab_drag_controller.cc:2572-2573`). Across tab strips, it detaches from the attached model and inserts back into the source model (`tab_drag_controller.cc:2480-2489` for tabs, `2407-2413` for groups, `2537-2545` for splits).
- Restores the initial selection model if its indices are still valid, otherwise reselects the dragged contents (`tab_drag_controller.cc:2292-2307`).
- Calls `OnContextStoppedDragging()` if the drag is still in its source context (`tab_drag_controller.cc:2286-2288`). That runs `StoppedDragging` → **200 ms EASE_OUT** back to the original slot.
- Calls `OnContextDraggedTabsDetached()` if the drag is in another context (`tab_drag_controller.cc:2288-2290`); `DraggedTabsDetached()` only calls `OnStoppedDragging()` on the browser controller and does not start a `BoundsAnimator` settle ([`tab_strip.cc:722-726`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#722)).
- Activates the source widget at the end (`tab_drag_controller.cc:2309-2313`).

#### Cancel matrix

| Trigger | Code path | Result |
| --- | --- | --- |
| Escape key | `EventTracker::OnEvent` key `VKEY_ESCAPE` → callback `EndDrag(kCancel)` | Revert, unless source context no longer exists |
| Any non-Escape key | `EventTracker::OnEvent` → `EndDrag(kComplete)` | **Completes the drag at the current position**, does not revert ([`tab_drag_controller.cc:320-328`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#320)) |
| Mouse capture lost | `TabDragContextImpl::OnMouseCaptureLost` → `EndDrag(kCaptureLost)` | Cancel/revert; ignored while dragging a window or in system DnD, where `RunMoveLoop` result decides |
| Mouse release | `OnMouseReleased` → `EndDrag(kComplete)` | Complete and settle 200 ms EASE_OUT |
| Gesture end / scroll end / fling start | `TabDragContextImpl::OnGestureEvent` → `EndDrag(kComplete)` | Complete |
| Gesture long tap / tap down | `TabDragContextImpl::OnGestureEvent` → `EndDrag(kCancel)` | Cancel/revert ([`tab_strip.cc:206-235`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#206)) |
| Native move loop returns canceled (e.g. Escape hides a newly detached window) | `TabDragController::RunMoveLoop` → `EndDrag(kCancel)` | Cancel/revert ([`tab_drag_controller.cc:2083-2088`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2083)) |
| Release before 10-DIP threshold | `EndDragImpl` sees `previous_state == kNotStarted` | No revert or settle animation |

Special case — **Escape after moving every tab into another window does not revert**: `OnSourceTabStripEmpty()` sets `source_context_ = nullptr` ([`tab_drag_controller.cc:987-991`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#987)), so the `source_context_ ? ... : Normal` expression at `tab_drag_controller.cc:915-917` treats the cancel as `kNormal` and the drag completes in place. The interactive test documents this explicitly at [`tab_drag_controller_interactive_uitest.cc:5374-5379`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller_interactive_uitest.cc#5374).

---

## 8. Detach, attach, and Windows-specific rules

### 8.1 Target hit test

A new/target tab strip is hit with the **cursor position**, not the dragged cluster's bounds.

- `DoesTabStripContain` converts the screen point to strip coordinates and requires:
  - `x` in `[TabDragAreaBeginX(), TabDragAreaEndX())` (left inclusive, right exclusive);
  - `y` between `tabstrip_bounds.y() - 15` and `tabstrip_bounds.bottom() + 15`, inclusive.
- Defined at [`tab_drag_controller.cc:1470-1486`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1470); constants at `tab_drag_controller.cc:397-400`; `GetTabDragAreaWidth` at `tab_strip.cc:536-549`.

`GetDragTargetForPoint` returns a target context only if the window can accept tabs and the point is inside a strip's drag area; otherwise, while dragging a window it returns `attached_context_`, and while dragging tabs it returns `nullptr` ([`tab_drag_controller.cc:1433-1468`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1433)).

A foreign window is attachable only if (`CanAttachTo`, [`tab_drag_controller.cc:3115-3215`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#3115)):

- the browser view exists and its widget is not closed;
- its tab strip is not empty;
- on Aura/Windows, `wm::GetModalTransient(window)` is null (no modal dialog on the target);
- it supports `WindowFeature::kFeatureTabStrip`;
- it has the same `Profile`;
- it has the same `BrowserWindowInterface::Type`; for `TYPE_APP`, the app name must also match.

The `kTouchVerticalDetachMagnetism = 50` constant is defined at `tab_drag_controller.cc:397` but is **not referenced anywhere in the drag controller or tab-strip production code** of this revision. The only reference observed is a test helper taking `max(kTouchVerticalDetachMagnetism, kVerticalDetachMagnetism)` ([`tab_drag_controller_interactive_uitest.cc:746-747`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller_interactive_uitest.cc#746)). The actual containment test always uses `kVerticalDetachMagnetism` = 15.

### 8.2 No target: detach into a new browser and drag the window

If `target_context == nullptr`, `ContinueDragging` calls `DragBrowserToNewTabStrip(nullptr, point)` → `DetachIntoNewBrowserAndRunMoveLoop(point)` ([`tab_drag_controller.cc:1101-1106`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1101), [`tab_drag_controller.cc:1145-1157`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1145), [`tab_drag_controller.cc:1821-1998`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1821)).

New-window sizing (`CalculateDraggedWindowSize`, [`tab_drag_controller.cc:2820-2871`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2820)):

- Start from `initial_window_size_`, the source top-level widget's restored size (`tab_drag_controller.cc:606-610`).
- Work area is the display nearest the last drag point (`tab_drag_controller.cc:2824-2829`).
- If the size covers the work area in both axes, or exceeds it in an axis, clamp that axis to `work_area_size - 2 * kMaximizedWindowInset` = work area − 20 DIP (`kMaximizedWindowInset = 10`, lines `125-129`; logic lines `2836-2845`).
- If the source is currently maximized, the new size is at least half the current maximized window's width and height (`tab_drag_controller.cc:2847-2868`).
- `CreateBrowserForDrag` sets `create_params.initial_bounds` to this size, `in_tab_dragging = true`, and `initial_show_state = kDefault`, then (non-ChromeOS) sets the bounds again (`tab_drag_controller.cc:2958-3044`).

For Windows specifically, a new browser from a maximized window is **not** re-maximized. `CompleteDrag` puts the "maximize the new window if the source was maximized/fullscreen" block inside:

```cpp
#if !BUILDFLAG(IS_WIN) && !BUILDFLAG(IS_LINUX) && !BUILDFLAG(IS_MAC)
```

— [`tab_drag_controller.cc:2633-2652`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2633). The comment says keeping the maximized state breaks snap-to-grid on Windows.

### 8.3 Windows uses the native `SC_MOVE` loop, not system drag-and-drop

`ShouldDragWindowUsingSystemDnD()` is `return !GetAttachedBrowserWidget()->IsMoveLoopSupported();` ([`tab_drag_controller.cc:1266-1268`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1266)).

On Windows:

- `DesktopWindowTreeHostWin` derives from `DesktopWindowTreeHost` ([`desktop_window_tree_host_win.h:48-52`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/desktop_aura/desktop_window_tree_host_win.h#48)) and does not override `IsMoveLoopSupported`; the base implementation returns `true` ([`desktop_window_tree_host.cc:21-23`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/desktop_aura/desktop_window_tree_host.cc#21)). `DesktopNativeWidgetAura` forwards to it ([`desktop_native_widget_aura.cc:1293-1297`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/desktop_aura/desktop_native_widget_aura.cc#1293)). Therefore Windows takes the move-loop path, not `kDraggingUsingSystemDnD`.
- When dragging the entire window by all tabs (or the focused group header), `Drag()` calls `RunMoveLoop` directly (`tab_drag_controller.cc:818-847`). For a subset detached into a new window, `DetachIntoNewBrowserAndRunMoveLoop` creates and shows the new browser, then calls `RunMoveLoop` (`tab_drag_controller.cc:1931-1997`).
- `TabDragController::RunMoveLoop` sets `current_state_ = kDraggingWindow`, releases mouse capture while the controller is temporarily not owned by the tab context, and invokes `move_loop_widget_->RunMoveLoop(drag_offset, move_loop_source, escape_behavior)` ([`tab_drag_controller.cc:2000-2052`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2000)). The escape behavior is `kHide` only for a newly created browser (`is_dragging_new_browser_`), otherwise `kDontHide` (`tab_drag_controller.cc:2035-2038`).
- The Windows widget path reaches `HWNDMessageHandler::RunMoveLoop`. Its complete body is:

  ```cpp
  ::ReleaseCapture();
  MoveLoopMouseWatcher watcher(msg_handler_weak_factory_.GetWeakPtr(),
                                 hide_on_escape);
  base::CurrentThread::ScopedAllowApplicationTasksInNativeNestedLoop allow;
  ::SendMessage(hwnd(), WM_SYSCOMMAND, SC_MOVE | 0x0002,
                 static_cast<LPARAM>(::GetMessagePos()));
  // Windows doesn't appear to offer a way to determine whether the user
  // canceled the move or not. We assume if the user released the mouse it was
  // successful.
  return watcher.got_mouse_up();
  ```

  — [`hwnd_message_handler.cc:1021-1035`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/win/hwnd_message_handler.cc#1021).

  `0x0002` is `SC_DRAGMOVE` (the source comments on this at `hwnd_message_handler.cc:3996-4000`). `EndMoveLoop()` sends `WM_CANCELMODE` (`hwnd_message_handler.cc:1038-1040`). `drag_offset` and `source` are not used by the Windows `HWNDMessageHandler::RunMoveLoop`; the initial origin was already set by `TabDragController::RunMoveLoop` before entering the loop (`tab_drag_controller.cc:2012-2013`).

- `MoveLoopMouseWatcher` installs a thread mouse hook and key hook ([`hwnd_message_handler.cc:93-216`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/win/hwnd_message_handler.cc#93)):
  - `WM_LBUTTONUP` sets `got_mouse_up_ = true` (lines `192-200`);
  - `VK_ESCAPE` sets `DWMWA_TRANSITIONS_FORCEDISABLED` to `TRUE`, and if `hide_on_escape_` is true calls `host_->Hide()` (lines `203-215`).
  - If hook installation fails, `got_mouse_up_` is initialized true so the drag is treated as successful (lines `158-162`).

- `DesktopWindowTreeHostWin::RunMoveLoop` converts `moved` into `Widget::MoveLoopResult::kSuccessful` / `kCanceled` and calls `dispatcher()->OnHostLostMouseGrab()` after the loop because the loop swallows the terminating `WM_LBUTTONUP` ([`desktop_window_tree_host_win.cc:681-703`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/desktop_aura/desktop_window_tree_host_win.cc#681)). Back in `TabDragController::RunMoveLoop`, `kDraggingWindow` ends with `EndDrag(kCanceled ? kCancel : kComplete)` (`tab_drag_controller.cc:2083-2088`).

- **Re-attaching while dragging a window on Windows is deferred until the move loop exits.** The code comments: "on non-ash Windows, it seems that running the move loop implicitly activates the window when done, leading to all sorts of flicker. So, on non-ash Windows, instead we process the move after the loop completes." `DragBrowserToNewTabStrip` sets `tab_strip_to_attach_to_after_exit_ = target_context` and `current_state_ = DragState::kWaitingToDragTabs` when `can_release_capture_` is true (true on Windows and macOS; false on Linux and ChromeOS per `Init`, lines `473-482`), then returns (`tab_drag_controller.cc:1205-1236`). After the native loop returns, `RunMoveLoop` performs `DetachAndAttachToNewContext`, sets `kDraggingTabs`, calls `StartDraggingTabsSession(false, GetCursorScreenPoint())`, and activates the attached widget (`tab_drag_controller.cc:2069-2083`).

### 8.4 All tabs / focused group header: moving the window

If `num_dragging_tabs == model->count()` or a focused-group header is dragged, the code restores the source window first if it was maximized/fullscreen (on Windows this is the source window itself, not a new window), then runs the move loop relative to the original press point ([`tab_drag_controller.cc:818-847`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#818)). `RestoreAttachedWindowForDrag` disables visibility animations, calls `Restore()`, then sets the restored size ([`tab_drag_controller.cc:2809-2818`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#2809)). If that window drag is later canceled/reverted, `RevertDrag` calls `MaximizeAttachedWindow()` again (`tab_drag_controller.cc:2283-2285`).

While in `kDraggingWindow`, a 750 ms timer brings the browser window under the cursor to the front so it can become a drop target ([`tab_drag_controller.cc:1132-1135`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1132), implementation `2726-2787`).

---

## 9. Edge cases and exact behavior

1. **Press, move 9.9 DIP, release:** no drag starts; click/selection behavior only. The test is strict `> 10` in Euclidean screen distance (`tab_drag_controller.cc:1062-1070`).

2. **Press, move exactly 10.0 DIP:** still no drag. Move more than 10.0 DIP in any direction to start.

3. **Drag a selected tab at the start of a multi-selection:** the dragged views are laid out as a contiguous cluster with `TabStyle::GetTabOverlap() = 18` DIP overlap (`tab_strip.cc:619-634`). If the selected tabs were not consecutive, they animate together at drag start using `BoundsAnimator` (200 ms EASE_OUT), and the first session move skips the 16-DIP reorder gate because `initial_move_ && !AreTabsConsecutive()` (`dragging_tabs_session.cc:96-104`, `tab_strip.cc:794-835`).

4. **Narrow / pinned tabs:** the reorder gate shrinks with the width of `tab_at(to_index)`: `round(width / 256 * 16)` DIP. It is not always 16 DIP (`dragging_tabs_session.cc:89-94`). Pinned selected tabs are moved only within the pinned prefix; mixed pinned/unpinned selections are split into pinned and unpinned moves (`tab_strip_model.cc:1178-1204`).

5. **Model move is a no-op:** `last_move_attached_context_loc_` is not advanced because the code checks that the last dragged item actually changed index (`dragging_tabs_session.cc:143-149`). The next pointer move is still measured from the old location.

6. **Dragging a group header:** the whole group is dragged and `can_insert_into_groups` is false, so no candidate inside a group is valid (`tab_strip.cc:570-580`, `1052-1085`). `CalculateGroupForDraggedTabs` is not used; the group is moved with `MoveGroupTo` (`dragging_tabs_session.cc:135-141`). If the `kCollapseTabGroupDuringDrag` feature is enabled, a non-collapsed dragged group is collapsed on start and restored on stop (`tab_strip.cc:664-680`, `733-747`).

7. **Fully selected group not initiated from the header:** its header is inserted into `dragging_views` before its tabs (`tab_strip.cc:297-318`), and the group is carried along.

8. **Dragged tab or selected tabs into a group:** collapsed groups are invalid insertion targets; normal tabs can join a group according to the leaning logic in §5.4. Focus mode clamps unpinned drags to the focused group (`tab_strip.cc:583-602`).

9. **Split tabs:** no candidate may fall between two tabs with the same split ID (`tab_strip.cc:1087-1094`). `RevertSplitAt` handles split-specific revert (`tab_drag_controller.cc:2512-2574`).

10. **Scrolled / overflowed tab strip:** the final insertion index is clamped so the first dragged tab stays in the visible index range: `min(index, max(0, last_visible_index + 1 - num_dragged_tabs))` (`tab_strip.cc:608-616`). `GetTabDragAreaWidth()` uses the larger of available tab-container width and tab-strip width (`tab_strip.cc:536-549`).

11. **Tab strip becomes empty mid-drag:** `OnSourceTabStripEmpty` clears `source_context_` (`tab_drag_controller.cc:987-991`). Escape/cancel then completes rather than reverts (`tab_drag_controller.cc:915-917`; test comment `tab_drag_controller_interactive_uitest.cc:5374-5379`).

12. **A dragged tab is removed during the drag:** `OnTabWillBeRemoved` ends the drag with `kComplete` unless removal is caused by the drag itself (`is_mutating_`); `CanRemoveTabDuringDrag` returns `!IsDraggingTab(contents) || is_mutating_` (`tab_drag_controller.cc:741-754`). A tab added while `kDraggingWindow` also ends the drag with `kComplete` unless it is the controller's own mutation (`tab_drag_controller.cc:727-739`).

13. **Target window with modal, different profile, different browser type, empty tab strip, or no tab strip:** cannot be attached to (`tab_drag_controller.cc:3115-3215`). The dragged tabs then detach into a new browser.

14. **Drop just outside the tab strip vertically:** up to and including 15 DIP above the strip top or below the strip bottom still counts as "inside" (`DoesRectContainVerticalPointExpanded`, `tab_drag_controller.cc:233-239`, `1470-1486`). Beyond that, the strip is no longer the target and the tabs detach.

15. **Mouse capture loss while dragging a window:** `EndDrag(kCaptureLost)` is ignored for `kDraggingWindow` and `kDraggingUsingSystemDnD`; the native loop's result (`kSuccessful`/`kCanceled`) decides the end (`tab_drag_controller.cc:885-897`, `2083-2088`).

16. **Escape while dragging a newly detached window on Windows:** `MoveLoopMouseWatcher::KeyHook` disables DWM transitions and hides the new browser when `hide_on_escape_` is true (`hwnd_message_handler.cc:203-215`); the loop returns canceled and `TabDragController` calls `EndDrag(kCancel)` (`tab_drag_controller.cc:2083-2088`). If the tabs came from an existing source context, `RevertDrag` puts them back.

17. **Non-Escape key during a drag:** completes the drag at the current position (it does not cancel). This is the `else if (key_code != VKEY_ESCAPE)` branch in `EventTracker::OnEvent` (`tab_drag_controller.cc:320-328`).

18. **Animation timing under reduced animation settings:** `TabCollectionAnimatingLayoutManager` calls `RichAnimationDuration(200ms)`, which is zero when `ShouldRenderRichAnimation()` is false (Windows checks `SPI_GETCLIENTAREAANIMATION`, `animation_win.cc:38-49`). The `BoundsAnimator` default used for dragged-tab settling is not passed through `RichAnimationDuration` in `TabStrip`; it remains `200ms` unless a `ScopedAnimationDurationScaleMode` multiplier is set. Do not assume both curves are disabled together.

19. **Dragging a window with all tabs:** a new window is not created; the existing window is restored (if maximized/fullscreen) and moved. Dropping over another strip reattaches after the move loop exits on Windows (`tab_drag_controller.cc:1205-1236`, `2069-2083`).

20. **Dragged window from a maximized source on Windows:** new window is created restored, not maximized (`tab_drag_controller.cc:2633-2652`); its size is derived from the restored source size with the work-area and half-maximized-size rules in `CalculateDraggedWindowSize` (`tab_drag_controller.cc:2820-2871`).

21. **Dragging a subset, then the rest of the tabs close before detaching:** `DetachIntoNewBrowserAndRunMoveLoop` checks `attached_context_->GetTabStripModel()->count() == drag_data_.num_dragging_tabs()` and, instead of creating a new browser, restores/moves the existing window with `RunMoveLoop` (or starts system DnD where the move loop is unsupported) at [`tab_drag_controller.cc:1821-1849`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc#1821).

---

## 10. Minimal implementation checklist

If reproducing Chromium's behavior, the observable parameters at this commit are:

1. **On press:** select/update selection; record press point and cursor ratio inside the source tab; create drag state in `kNotStarted`; do not move anything yet.
2. **Drag start:** start only when `sqrt(dx² + dy²) > 10` DIP in screen coordinates. Press/release without crossing that threshold changes nothing.
3. **Dragged set:** selected tabs, plus group headers for fully selected groups; pressing a group header drags the header and its whole group. All tabs (or focused group header) means move the window.
4. **Cluster positioning:** dragged views are packed left-to-right with an 18-DIP overlap (`x += width - 18`) and the cursor offset is `mouse_offset` from §4.1; clamp the cluster to `[0, max(0, drag_area_width - cluster_width)]`.
5. **Reordering:** propose an insertion index by minimizing `abs(cluster_left - candidate_ideal_left)` over valid candidates; disallow insertion in the dragged range, collapsed-group interiors, group interiors when dragging a group header, and inside a split. Apply a model move only when `just_attached`, when cursor x moved more than `round(tab_at(to_index).width() / 256 * 16)` DIP since the last successful model move, or on the initial move when selected tabs are non-consecutive.
6. **During reorder:** dragged views follow the cursor directly (except non-consecutive initial gathering), while stationary tabs animate to new layout positions with **200 ms EASE_IN_OUT** (`2t²` then `1 - 2(1-t)²`).
7. **On release:** leave tabs in the resulting model order; animate each dragged view from its release bounds to its final ideal bounds with **200 ms EASE_OUT** (`1 - (1-t)²`), then reparent it back to the normal tab container.
8. **On cancel (Escape / capture loss / gesture cancel):** restore the original model order and selection, then animate back with the same 200 ms EASE_OUT when still in the source context. Ignore cancel if the source context was emptied by moving all tabs elsewhere.
9. **On cross-window moves:** a cursor within the target strip's drag area and within 15 DIP vertically of its tab strip targets that strip; only same-profile, same-type, non-empty tab strips without a modal are attachable. Otherwise detach into a new restored window and, on Windows, run the native `SC_MOVE` loop.

---

## 11. Source map (all links pinned to the revision)

- Event handling and selection: [`chrome/browser/ui/views/tabs/tab.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.cc)
- Tab strip / drag context / insertion math / drag-end settle: [`chrome/browser/ui/views/tabs/tab_strip.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc)
- Drag controller, start threshold, cancel/revert, Windows move-loop use: [`chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.cc), [`tab_drag_controller.h`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller.h)
- Cursor offset, reorder threshold, group leaning: [`chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/dragging_tabs_session.cc)
- Stationary-tab animation: [`chrome/browser/ui/views/tabs/common/tab_collection_animating_layout_manager.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/tab_collection_animating_layout_manager.cc), [`tab_strip_collection_controller.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/tab_strip_collection_controller.cc), [`unpinned_tab_container_view.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/unpinned_tab_container_view.cc)
- Tab dimensions and overlap: [`chrome/browser/ui/tabs/tab_style.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc)
- Model move rules: [`chrome/browser/ui/tabs/tab_strip_model.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_strip_model.cc)
- `BoundsAnimator`: [`ui/views/animation/bounds_animator.h`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/bounds_animator.h), [`bounds_animator.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/bounds_animator.cc)
- Easing and animation timing: [`ui/gfx/animation/tween.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc), [`slide_animation.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/slide_animation.cc), [`linear_animation.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/linear_animation.cc), [`animation.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/animation.cc), [`animation_win.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/animation_win.cc)
- Windows native move loop: [`ui/views/win/hwnd_message_handler.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/win/hwnd_message_handler.cc), [`ui/views/widget/desktop_aura/desktop_window_tree_host_win.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/desktop_aura/desktop_window_tree_host_win.cc), [`desktop_window_tree_host.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/desktop_aura/desktop_window_tree_host.cc), [`desktop_native_widget_aura.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/desktop_aura/desktop_native_widget_aura.cc)
- Behavior tests / comments: [`chrome/browser/ui/views/tabs/dragging/tab_drag_controller_interactive_uitest.cc`](https://chromium.googlesource.com/chromium/src/+/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/dragging/tab_drag_controller_interactive_uitest.cc)
