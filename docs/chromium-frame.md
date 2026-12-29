# Chromium Windows Chrome Refresh frame and tab geometry

Reference for Chromium **159.0.8154.113** at revision
[`d5259508ce2741a8a95a777bc5322901f84ffbf2`](https://github.com/chromium/chromium/tree/d5259508ce2741a8a95a777bc5322901f84ffbf2).
Every link below is pinned to that revision.

## Scope and conventions

- Windows desktop, LTR, non-touch (`touch_ui == false`), normal browser window,
  horizontal tab strip, default features.
- All numbers are DIPs unless noted.
- `W` = window visual-client-area width. `H` is not needed for the top chrome.
- "Restored" = normal (neither maximized nor fullscreen).
- Assumes caption buttons, tab search, and the new-tab button are all visible,
  and no bookmark bar or infobar is shown.
- The tab strip implementation is the default one: `kTabStripUnification` is
  [`FEATURE_DISABLED_BY_DEFAULT`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/features.cc#L23),
  so `CreateHorizontalTabStripRegionView()` returns
  [`HorizontalTabStripRegionViewOld`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L1149-L1155).

## 1. Top-chrome layout

```
y=0   +------------------------- tab strip region: (0,0,W-137,41) -------------------------+ [caption buttons]
      |  tab search (6..34)   |        tab strip view (x=28, width=W_tabs, h=41)            |
y=40  |--------------------------------------------------- toolbar overlap = 1 -------------|
      | toolbar: (0,40,W,46), interior margin 6; location bar y=46..80                      |
y=86  +--------------------------------------------------------------------------------------+
      | browser contents
```

| Element | Bounds in window coordinates | Source |
| --- | --- | --- |
| Horizontal tab strip region | `x=0, y=0, w=W-137, h=41` | [GetBoundsWithExclusion](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/layout/browser_view_layout_impl.cc#L168-L193), [tab strip exclusion](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/layout/browser_view_tabbed_layout_impl.cc#L1438-L1453) |
| Tab search combo button (outer) | `x=6, y=0, w=28, h=41` | [AdjustViewBoundsRect](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L696-L705), [UpdateButtonBorders](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L585-L617) |
| Tab search visible button | `x=6, y=6, w=28, h=28` | [combo border insets](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L585-L617), [button size](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/shared/tab_strip_flat_edge_button.cc#L88-L100) |
| Tab strip view | `x=28, y=0, w=W_tabs, h=41` | [UpdateTabStripMargin](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L619-L694) |
| New-tab button view | `x=W_tabs+22, y=0, w=28, h=41` | [Layout](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L347-L380) |
| New-tab visible button | `x=W_tabs+22, y=6, w=28, h=28` | [UpdateButtonBorders](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L585-L617) |
| Toolbar | `x=0, y=40, w=W, h=46` | [CalculateTopContainerLayout](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/layout/browser_view_tabbed_layout_impl.cc#L1434-L1472), [toolbar height](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_view.cc#L1415-L1442) |
| Top container / content top | `y=0`, height `86` | [tab strip bottom 41 minus overlap 1, toolbar 46](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/layout/browser_view_tabbed_layout_impl.cc#L1434-L1468) |

The toolbar is laid out at `tab_strip_bottom - kTabstripToolbarOverlap`, i.e.
`41 - 1 = 40`, so the tab strip overlaps the toolbar by **1 DIP** and the
combined top chrome is **86 DIP** high:
[`params.SetTop(tabstrip_bounds.bottom() - kTabstripToolbarOverlap)`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/layout/browser_view_tabbed_layout_impl.cc#L1445-L1448).
The toolbar itself spans the full window width because `needs_exclusion` is
cleared after laying out the tab strip:
[lines 1460-1467](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/layout/browser_view_tabbed_layout_impl.cc#L1460-L1467).

### Why the tab strip region ends at `W-137`

`BrowserFrameViewWin::GetBrowserLayoutParams()` publishes the caption-button
container as the trailing exclusion with
`width = width() - caption.x()` and `height = caption.bottom() - top`:
[browser_frame_view_win.cc:136-161](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L136-L161).
The caption container is **137 DIP** wide, so `GetBoundsWithExclusion()` gives
the tab strip region `x=0, width=W-137`:
[browser_view_layout_impl.cc:168-193](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/layout/browser_view_layout_impl.cc#L168-L193).
For a normal browser there is no leading exclusion: `NormalBrowserSupportsWindowFeature()`
returns `false` for `kFeatureTitleBar`, so the window icon is not created and
the leading width is `0`:
[window_feature_controller.cc:78-91](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/window_feature_controller/window_feature_controller.cc#L78-L91),
[BrowserFrameViewWin constructor](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L96-L115).

## 2. Native tab strip dimensions and tab placement

Key constants, all from
[`chrome/browser/ui/layout_constants.cc`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc)
and [`chrome/browser/ui/tabs/tab_style.cc`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc):

| Constant | Value | Source |
| --- | ---: | --- |
| `kTabWidth` (core, excluding bottom extensions) | 232 | [tab_style.cc:27-28](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L27-L28) |
| Bottom extension width | 12 | [bottom radius](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L101-L107) |
| Standard tab width | **256** (`232 + 2*12`) | [GetStandardWidth](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L38-L47) |
| Tab overlap | **18** (`2*12 - (4 + 2)`) | [GetTabOverlap](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L109-L114) |
| `kTabHeight` | **35** (`34 + 1`) | [layout_constants.cc:116-117](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L116-L117) |
| `kTabStripPadding` | **6** | [layout_constants.cc:121-122](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L121-L122) |
| `kTabstripToolbarOverlap` | **1** | [layout_constants.cc:133-134](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L133-L134) |
| `kTabStripHeight` | **41** (`35 + 6`) | [layout_constants.cc:118-120](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L118-L120) |
| Tab view height (standard) | **41** | [TabStyle::GetStandardHeight](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L34-L36), [Tab::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.cc#L907-L911) |
| Pinned tab width | **64** (`24 + 20 + 20`) | [GetPinnedWidth](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L49-L60) |
| Minimum active tab width | **56** (`16 + 20 + 20`) | [GetMinimumActiveWidth](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L62-L83) |
| Minimum inactive tab width | **32** (`16 - 2 + 18`) | [GetMinimumInactiveWidth](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L85-L95) |

The tab strip's preferred height is `kTabStripHeight = 41`:
[TabContainer::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_container.cc#L929-L945),
[TabStrip::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#L2220-L2232).

### Tab strip left/right margins

With tab search visible (the default):

- Left margin: **28 DIP**. Derivation:
  `(tab search width 28 + 6) + 6 - bottom extension 12 = 28`.
- Right margin: **34 DIP**. Derivation:
  `new-tab width 28 + 6 = 34`.
- The two margins are applied via `views::kMarginsKey` with
  `gfx::Insets::TLBR(0, 28, 0, 34)`: [UpdateTabStripMargin](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L619-L694).
- If tab search is hidden, the left margin is **0** and the tab strip starts at
  `x=0`; the right margin remains 34.
- The tab strip flexes between zero and its preferred width
  ([flex rule](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L216-L222)).

### Tab bounds (`CalculateTabBounds`)

For tabs with final width `w`, height is always **41**:

- `x_0 = 0` (relative to the tab strip), `y = 0`.
- `x_i = x_{i-1} + w_{i-1} - 18`.
- Each tab is `gfx::Rect(x_i, 0, w_i, 41)`:
  [tab_strip_layout.cc:139-165](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip_layout.cc#L139-L165).

With enough horizontal space for all unpinned tabs at their standard width
(`256`), the step is **238 DIP** (`256 - 18`):

- `W_tabs = 256 + (N-1)*238 = 238*N + 18`.
- Tab `i` (0-based): `x = 238*i`, `right = 238*i + 256`, `width = 256`,
  `height = 41`.
- In window coordinates add the tab strip left margin `28`: tab 0 is
  **`x=28..284`**; tab `i` is `x = 28 + 238*i` to
  `x = 28 + 238*i + 256`.

| Standard tabs `N` | `W_tabs` | Tab 0 (window x) | Tab 1 (window x) | Tab 2 (window x) | New-tab visible x |
| ---: | ---: | --- | --- | --- | --- |
| 1 | 256 | 28..284 | - | - | 278..306 |
| 2 | 494 | 28..284 | 266..522 | - | 516..544 |
| 3 | 732 | 28..284 | 266..522 | 504..760 | 754..782 |

All tab x values in this table are relative to the window's left edge and
include the 28-DIP leading tab search margin. New-tab `x = 28 + W_tabs - 6`.
If tab search is hidden, subtract 28 from every x in the table; the relative
overlap stays 18.

## 3. Tab shape, insets and separators

All shape logic is in
[`HorizontalTabStyleViews`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc).

| Property | Value | Source |
| --- | ---: | --- |
| Top corner radius (ideal) | **10** | [GetTopCornerRadius](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L97-L99) |
| Top corner radius (effective) | `clamp((w - 20)/3, 0, 10)`; **10** at standard width | [GetTopCornerRadiusForWidth](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L895-L905) |
| Bottom corner radius / extension | **12** | [GetBottomCornerRadius](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L101-L107) |
| Separator size | **2 x 16** | [tab_style.cc:20-24](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L20-L24), [GetSeparatorSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L122-L124) |
| Separator margins | top **6**, left **2**, bottom **6**, right **2** | [GetSeparatorMargins](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L126-L131) |
| Separator corner radius | **1** (`width/2`) | [GetSeparatorCornerRadius](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L133-L135) |
| Total separator footprint | **6 DIP** horizontally (`2 + 2 + 2`) | [GetTabOverlap](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L109-L114) |
| Contents insets (`TabStyle`) | top **12**, left **20**, bottom **12**, right **20** | [GetContentsInsets](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_style.cc#L331-L341) |
| Contents insets (horizontal style) | top **12**, left **20**, bottom **13**, right **20** | [HorizontalTabStyleViews::GetContentsInsets](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L407-L430) |

Constants behind the insets:
`kTabVerticalPadding=6`, `kTabHorizontalPadding=8`,
`kTabPreTitlePadding=8`, `kTabAfterTitlePadding=4`,
`kTabStackDistance=6`, `kTabCloseButtonSize=16` (non-touch, rounded icons off):
[layout_constants.cc:108-132](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L108-L132).

### Painted tab geometry (standard 256 x 41 tab at 1x scale)

- **Active tab fill** (`kActiveTab` path):
  - starts at `x = tab.x + 12`, ends at `tab.right - 12` at the top;
  - top `y = tab.y + 6`;
  - the 12-DIP bottom-corner extension starts at `y = tab.y + 28` and curves
    outward to the full tab bounds `x = tab.x` / `x = tab.right` at
    `y = tab.y + 40`; the final 1-DIP toolbar-overlap extension reaches
    `y = tab.y + 41` (toolbar starts at `y = 40`), so the active fill paints
    1 DIP into the toolbar;
  - top corners radius **10**; bottom corners radius **12**.
  - Source: [GetPath](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L190-L225),
    [path construction](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L265-L321).
- **Selected / hover / inactive highlight** (`kHighlight` path): a detached
  rounded rectangle at
  `x = tab.x + 12`, `y = tab.y + 6`, width `w - 24` (**232** at standard),
  height **28**, radius **10** on all four corners (at standard width):
  [lines 90-188](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L90-L188).
- **Hit test** (`kHitTest` path): `x = tab.x + 12`, `y = tab.y + 6`,
  width `w - 24`, height **35** (to `tab.bottom`), top radius 10 and bottom
  radius 0. In maximized/fullscreen (condensed frame) it extends to
  `y = tab.y` with top radius 0: [lines 97-131](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L97-L131).

### Separator placement

At 1x scale with zero tab stroke, for a standard tab:

- Leading separator: `x = tab.x + 8`, `y = tab.y + 12`, `w=2, h=16`.
- Trailing separator: `x = tab.right - 10`, `y = tab.y + 12`,
  `w=2, h=16`.
- Formulas: `leading.x = aligned.x + bottom_radius(12) - margin.right(2) -
  width(2)`; `trailing.x = aligned.right - bottom_radius(12) + margin.left(2)`;
  `y = aligned.y + (visible_height - (16 + 6 + 6))/2 + 6`.
  Source: [GetSeparatorBounds](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L467-L505).

`visible_height` is the tab height minus `kTabstripToolbarOverlap`
(`41 - 1 = 40`). With the default disabled `kTabStripUnification`, the first
tab draws no leading separator; the last tab draws a trailing separator between
it and the new-tab button unless active/selected/hovered/grouped per the state
rules:
[GetSeparatorOpacity](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L535-L621).
Separators are 2 x 16 with radius 1, drawn at those bounds:
[PaintSeparators](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/common/horizontal_tab_style_views.cc#L857-L887).

Tab stroke thickness is **0** by default; it is **1** only when the browser is
using a system theme and the contrast fallback applies:
[TabStrip::GetStrokeThickness](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#L2122-L2130),
[BrowserView::ShouldDrawTabStrokes](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_view.cc#L1409-L1436).

## 4. Tab search and new-tab buttons

### Tab search (leading control)

- The horizontal tab strip creates a `TabStripComboButton`; for
  `Context::kHorizontalTabStrip` it creates only the end button, which is the
  tab-search button: [tab_strip_combo_button.cc:94-95](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/shared/tab_strip_combo_button.cc#L94-L95),
  [GetEndButtonActionId](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/shared/tab_strip_combo_button.cc#L468-L474).
- `prefs::kTabSearchPinnedToTabstrip` is registered with default **true**, so
  the button is visible by default:
  [tab_strip_prefs.cc:23-27](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_strip_prefs.cc#L23-L27),
  [GetTabSearchPosition returns leading horizontal tabstrip](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_strip_prefs.cc#L50-L60).
- Button size: **28 x 28** (`kVerticalTabStripTopContainerButtonSize = 28`):
  [TabStripFlatEdgeButton::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/shared/tab_strip_flat_edge_button.cc#L88-L100),
  [layout_constants.cc:192-193](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L192-L193).
- Icon size: **18** (`kVerticalTabStripComboButtonIconSize`):
  [tab_strip_flat_edge_button.cc:80-81](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/shared/tab_strip_flat_edge_button.cc#L80-L81),
  [layout_constants.cc:178-179](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L178-L179).
- Corner radius: default **10** (all corners; flat-edge radius constant is 2
  only when a flat edge is used, which it is not for the single horizontal
  end button):
  [GetButtonCornerRadii](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/shared/tab_strip_flat_edge_button.cc#L304-L319).
- Outer combo bounds are **28 x 41** at `x=6, y=0`; the visible 28 x 28
  button is at `x=6, y=6`:
  [combo/border](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L585-L617),
  [position](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L696-L705).
- It overlaps the tab strip by **6 DIP**: the tab strip starts at `x=28`, the
  button ends at `x=34`.

### New-tab button (trailing control)

- Class: `NewTabButton`, a `TabStripControlButton`:
  [new_tab_button.h](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/new_tab_button.h#L25-L32).
- Size: **28 x 28** (`TabStripControlButton::kButtonSize`); icon **16**
  (`kIconSize`):
  [tab_strip_control_button.cc:63-64](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip_control_button.cc#L63-L64).
- Corner radius: **14** (`kButtonSize.width() / 2`):
  [GetCornerRadius](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip_control_button.cc#L205-L207).
- Preferred size including the vertical fit border: **28 x 41**
  (`kButtonSize` enlarged by the border insets):
  [CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip_control_button.cc#L247-L253),
  [UpdateButtonBorders](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L585-L617).
- Position: `x = tab_strip.right - bottom_extension(12) + tab_strip_padding(6) +
  kNewTabButtonLeadingMargin(0) = tab_strip.right - 6`; `y = 0`, size
  `28 x 41`:
  [Layout lines 361-379](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L361-L379).
  Its 28 x 28 painted button is therefore at `y=6..34`.
  With `tab_strip.x = 28`, this is **`x = 28 + W_tabs - 6 = W_tabs + 22`**.
- The reserved right margin is 34 DIP
  (`new_tab_width 28 + kTabStripPadding 6`), so the tab strip's flex width is
  reduced accordingly: [UpdateTabStripMargin](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/horizontal_tab_strip_region_view.cc#L631-L693).

## 5. Windows caption buttons (window controls)

Source files:
[`window_frame_util.h`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/frame/window_frame_util.h),
[`windows_caption_button.cc`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/windows_caption_button.cc),
[`browser_caption_button_container_win.cc`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_caption_button_container_win.cc),
and
[`browser_frame_view_win.cc`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc).

| Property | Value | Source |
| --- | ---: | --- |
| Base caption button width | **45** | [window_frame_util.h:18](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/frame/window_frame_util.h#L18) |
| Visual spacing | **1** | [window_frame_util.h:20](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/frame/window_frame_util.h#L20) |
| Button height (restored) | **29** | [window_frame_util.h:19](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/frame/window_frame_util.h#L19) |
| Minimize preferred width | **45** | [WindowsCaptionButton::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/windows_caption_button.cc#L55-L73), [GetBetweenButtonSpacing](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/windows_caption_button.cc#L159-L164) |
| Maximize / restore preferred width | **46** (`45 + 1`) | same |
| Close preferred width | **46** (`45 + 1`) | same |
| Total caption-controls region width | **137** (`45 + 46 + 46`) | sum of the three preferred widths |

Painted background rectangles are 45 DIP wide each with 1-DIP gaps because
each button paints its background inset by `GetBetweenButtonSpacing()` on the
left (0 for the first, 1 for the others):
[windows_caption_button.cc:90-99](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/windows_caption_button.cc#L90-L99),
so relative to the 137-DIP container the visual rectangles are:
minimize `0..45`, maximize/restore `46..91`, close `92..137`.

The container uses a horizontal `FlexLayout` with main-axis alignment `kEnd`
and cross-axis `kStretch`:
[browser_caption_button_container_win.cc:74-84](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_caption_button_container_win.cc#L74-L84).
`LayoutCaptionButtons()` places it at `x = width - 137` and sizes it with the
frame height:
[browser_frame_view_win.cc:727-745](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L727-L745).

## 6. Toolbar height, insets and margins

| Property | Value | Source |
| --- | ---: | --- |
| Toolbar height | **46** | [ToolbarView::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_view.cc#L1415-L1442) |
| `kLocationBarHeight` (non-touch) | **34** | [layout_constants.cc:90-91](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L90-L91), [LocationBarView::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/location_bar/location_bar_view.cc#L799-L804) |
| `kToolbarButtonHeight` (non-touch) | **34** | [layout_constants.cc:135-136](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L135-L136) |
| `TOOLBAR_INTERIOR_MARGIN` (non-touch) | **6 top, 6 left, 6 bottom, 6 right** | [layout_constants.cc:252-253](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L252-L253) |
| Default toolbar child margin | **2** left/right, 0 top/bottom | `kToolbarIconDefaultMargin = 2`: [layout_constants.cc:150-151](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L150-L151), [InitLayout](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_view.cc#L1595-L1600) |
| Location bar horizontal margin | **9** left/right, 0 top/bottom | `kLocationBarMargin = 9`: [layout_constants.cc:154-155](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L154-L155), [InitLayout](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_view.cc#L1603-L1608) |
| Toolbar button icon size | **20** (`kDefaultIconSizeChromeRefresh`) | [layout_constants.cc:135-139](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L135-L139), [layout_constants.h:376](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.h#L376) |
| Toolbar corner radius constant | **8** | [layout_constants.cc:162-165](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L162-L165) |

Height derivation:
`max(location_bar_height 34, back_forward_button_height 34) +
interior_margin.height (6 + 6) = 46`:
[ToolbarView::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_view.cc#L1433-L1438).
The toolbar's top is `40`, so its interior margin puts the location bar at
`y = 40 + 6 = 46` through `y = 80` (height 34), with 6 DIP below it to
`y = 86`.
`InitLayout()` sets `kCollapseMargins` true and the default `kMarginsKey` to
`gfx::Insets::VH(0, 2)`, then overrides the location bar to
`gfx::Insets::VH(0, 9)`:
[toolbar_view.cc:1595-1608](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_view.cc#L1595-L1608).
`LayoutCommon()` applies `TOOLBAR_INTERIOR_MARGIN` as the FlexLayout interior
margin:
[toolbar_view.cc:1714-1765](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_view.cc#L1714-L1765).

## 7. Restored versus maximized differences

Shared values: tab strip region `(0,0,W-137,41)`, toolbar `(0,40,W,46)`, top
chrome bottom/content top `y=86`, caption region width `137`, tab geometry
and button positions are identical.

| Property | Restored | Maximized | Source |
| --- | ---: | ---: | --- |
| `WindowTopY()` | **1** | **0** | [browser_frame_view_win.cc:577-583](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L577-L583) |
| `GetFrameHeight()` for caption container | **39** (`41 - 1 - 1`) | **40** (`41 - 0 - 1`) | [browser_frame_view_win.cc:567-575](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L567-L575) |
| Caption container bounds | `(W-137, 1, 137, 39)` | `(W-137, 0, 137, 40)` | [LayoutCaptionButtons](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L727-L745) |
| Caption container bottom | **40** | **40** | `y + height` |
| Caption button preferred height | **29** | **29** (clamped to `min(29, 41-2)`) | [WindowsCaptionButton::CalculatePreferredSize](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/windows_caption_button.cc#L55-L73) |
| Top/client inset with tab strip visible | **0** | **0** | [FrameTopBorderThickness](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L492-L509), [GetTopInset](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L168-L173) |
| Side/bottom resize border thickness | `SM_CXSIZEFRAME` in DIPs (DPI-dependent) | **0** | [FrameBorderThickness](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L485-L490) |
| Rounded window corners | **8** | **0** | [GetWindowRoundedCorners](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L419-L427) |

Details:

- With the tab strip visible, `FrameTopBorderThickness()` returns 0 in both
  states (`!is_fullscreen && GetTabStripVisible()`), and maximized also hits
  `needs_no_border`; therefore `LayoutClientView()` insets the client view by
  0 at the top: [browser_frame_view_win.cc:492-539](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L492-L539),
  [LayoutClientView](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L747-L755).
- Maximized caption-button height uses
  `min(kWindowsCaptionButtonHeightRestored, tabstrip_preferred_height - 2)`,
  which is `min(29, 39) = 29`:
  [windows_caption_button.cc:62-71](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/windows_caption_button.cc#L62-L71).
- The caption container's FlexLayout uses `kStretch` on the cross axis, so the
  child button views span the container height while the 29-DIP value is the
  button's preferred height:
  [browser_caption_button_container_win.cc:74-84](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_caption_button_container_win.cc#L74-L84).

## 8. Quick value summary

| Value | DIPs |
| --- | ---: |
| Window controls region width | 137 |
| Minimize / maximize-restore / close preferred widths | 45 / 46 / 46 |
| Caption button preferred height | 29 |
| Caption container height, restored / maximized | 39 / 40 |
| Caption container top, restored / maximized | 1 / 0 |
| Horizontal tab strip region height | 41 |
| Tab strip left margin with tab search / without | 28 / 0 |
| Tab strip right margin | 34 |
| Tab height and fill strip height | 41 |
| Standard tab width | 256 |
| Tab overlap / inter-tab step | 18 / 238 |
| Tab top corner radius / bottom radius / bottom extension | 10 / 12 / 12 |
| Tab contents insets (horizontal style) | 12 top, 20 left, 13 bottom, 20 right |
| Separator size / horizontal margins / corner radius | 2 x 16 / 2 each side / 1 |
| Separator footprint / vertical margins | 6 / 6 top, 6 bottom |
| Tab search outer / visible size | 28 x 41 / 28 x 28 |
| Tab search visible position | x=6, y=6 |
| New-tab visible size / radius / icon | 28 x 28 / 14 / 16 |
| New-tab visible position | x=W_tabs+22, y=6 |
| Toolbar height / top / interior margin | 46 / 40 / 6 |
| Top container height / content top | 86 / 86 |
| Restored window corner radius | 8 |

## 9. Blood Desktop implementation notes

The tables above describe the Chromium reference. In Blood the visible portion
of the tab strip occupies the first 40 DIPs. The toolbar supplies the shared
row at `y=40`. The active tab's body and two 12-DIP masks form the bottom
curve. The new-tab and tab-search buttons include their transparent top/bottom
padding in their hit areas. Windows takes the top 6 DIPs for resizing a
restored window. The mouse target for close excludes the 6-DIP border around
the 16-DIP icon, as in
[TabCloseButton::TargetForRect](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_close_button.cc#L174-L200).

Additional sources:

- The [custom theme mixer](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/themes/custom_theme_supplier.cc#L27-L41)
  [derives the omnibox background](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/themes/custom_theme_supplier.cc#L157-L164).
  For Spicy Red, [BlendForMinContrast](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/color_utils.cc#L646-L696)
  blends `#6f161c` toward Google Grey 900 (`#202124`) at alpha 164/255 to
  reach 1.3:1 contrast, producing `#3c1d21`.
- [Tab colors](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/tab_strip_color_mixer.cc#L136-L171)
  specify a 40% blend for inactive hover and the toolbar color for dividers.
- [Bookmark bar](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/bookmarks/bookmark_bar_view.cc#L712-L742),
  [button insets](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/chrome_layout_provider.cc#L70-L71)
  and [maximum button width](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/bookmarks/bookmark_button_util.h):
  28-DIP buttons, 6-DIP insets, 150-DIP maximum width.
- The new tab page borrows the [search field widths and spacing](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/resources/new_tab_page/app.css),
  [logo bounds](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/resources/new_tab_page/logo.css)
  and [shortcut tile sizes](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/webui/resources/cr_components/most_visited/most_visited.css).

See the [desktop guide](desktop.md) for user-visible differences. The Blood
layout tests assert key rectangles at 1120 DIPs. Font metrics, ellipsis,
fractional pixel rounding, condensed tabs and the Windows compositor can
change the rendered pixels. The tests do not compare against a running
Chromium installation.

## Windows page scrollbars

These are web content controls. The references below use the same Chromium 159
revision as the frame. The Blood UI shell draws them over the page texture
from layout metrics reported by Blood Browser.

| Behavior | Chromium source |
| --- | --- |
| Windows uses Fluent. The overlay feature defaults to disabled on Windows, so a classic scrollbar stays visible while needed. With the feature enabled, `device` consults `HKCU\Control Panel\Accessibility\DynamicScrollbars` (missing = 1); `classic` and `overlay` force a mode. | [Feature defaults and selection](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/features/native_theme_features.cc#L19-L83), [Windows setting](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/os_settings_provider_win.cc#L234-L260) |
| At 100%: 15 DIP across, 18 DIP per arrow button, centered 9 DIP rounded thumb with a 17 DIP minimum length. `thin` scales these by 2/3 (10, 12, 6, 11 respectively). Short tracks limit buttons to half the available length. | [Dimensions](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/native_theme_fluent.h#L34-L39), [thumb](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/native_theme_fluent.cc#L84-L90), [geometry](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/scroll/scrollbar_theme_fluent.cc#L55-L155), [thin scale](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/scroll/scrollbar_theme_aura.cc#L60-L62), [minimum](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/scroll/scrollbar_theme_aura.cc#L192-L204) |
| Track / thumb and arrows / hovered or pressed: light `#FCFCFC / #8B8B8B / #636363`, dark `#2C2C2C / #9F9F9F / #D1D1D1`. Segoe Fluent Icons U+EDD9–EDDC if installed; otherwise triangular paths. | [Colors](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/fluent_ui_color_mixer.cc#L16-L36), [state mapping](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/color_provider_utils.cc#L618-L633), [glyphs and alignment](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/native_theme_fluent.cc#L53-L132), [painting and fallback](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/native_theme_fluent.cc#L241-L284) |
| Proportional thumb length rounded to nearest, clamped to the track; position truncated along remaining travel. Arrows step 40 CSS px; track steps floor(87.5% of the port), at least 1 px. Repeat starts at 250 ms, 20 steps/s. Shift+click centers the thumb. Dragging too far sideways snaps back. | [Length and paging](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/input/scroll_utils.cc#L51-L73), [steps](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/input/scroll_utils.h#L20-L27), [position](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/layers/scrollbar_layer_impl_base.cc#L219-L254), [timing and drag slop](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/input/scrollbar.h#L18-L27), [Shift and snap-back](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/scroll/scrollbar_theme_aura.cc#L386-L429) |
| Overlay mode: scroll reveals a minimal thumb at 40% width. Hover expands a visible bar. After 750 ms idle, opacity fades over 100 ms. Invisible bars ignore hits and pointer proximity alone cannot revive them. | [Scale](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/overlay_scrollbar_constants.h#L15), [timing](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/overlay_scrollbar_constants.cc#L12-L20), [show](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/input/scrollbar_animation_controller.cc#L190-L213), [hover](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/input/scrollbar_animation_controller.cc#L301-L340), [hit testing](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/input/scrollbar_controller.cc#L65-L68) |

Fluent overlays [start hidden](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/trees/layer_tree_impl.cc#L2530-L2541).
Scrolling or [resizing the scrollport](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/layers/scrollbar_layer_impl_base.cc#L122-L145)
reveals them. A change to content length alone leaves them hidden. Each axis
[expands and contracts linearly](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/input/single_scrollbar_animation_controller_thinning.cc#L209-L299)
over [100 ms](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/platform/widget/compositing/layer_tree_settings.cc#L491-L497).
[Track and button opacity](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/cc/layers/painted_scrollbar_layer_impl.cc#L190-L224)
follows that expansion.

For CSS colors, hover and press use Chromium's
[two contrast passes](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/native_theme_base.cc#L570-L597):
[1.8 against the original](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/native_theme_fluent.cc#L144-L147)
and [3 against the track](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/color_utils.h#L41)
using [minimum blending](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/color_utils.cc#L646-L679).
Windows high contrast uses [system colors](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/color_provider_utils.cc#L662-L680)
and a [one-pixel outline](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/native_theme/native_theme_fluent.cc#L296-L321).

Blood rounds in logical pixels before the UI scales the result. Skia glyph
rasterization, fractional DPI rounding, smooth scrolling, compositor timing,
forced colors, live OS preference changes and subpixel overlay animation
can differ. Compare the [desktop guide](desktop.md) for layout limitations.
