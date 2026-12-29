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

## Cursor behavior

Same scope and Chromium revision as above: Windows desktop, normal restored
browser window, horizontal tab strip, non-touch. The `Win32 cursor` column
names the system cursor passed to `LoadCursor(nullptr, ...)` by
[`WinCursorFactory`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/win/win_cursor_factory.cc#L144-L171);
the actual pointer image can vary with the Windows pointer scheme and
accessibility settings.

### Dispatch and Win32 mapping

- `views` picks the deepest view under the pointer and asks it for its cursor:
  [`RootView::UpdateCursor`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/root_view.cc#L849-L855)
  and
  [`RootView::HandleMouseEnteredOrMoved`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/widget/root_view.cc#L946-L955).
  The default
  [`View::GetCursor`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/view.cc#L1719-L1721)
  returns `ui::Cursor()`, whose default type is `kNull`
  ([`cursor.h:89`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/cursor/cursor.h#L89)).
  `kNull` is documented as treated exactly like `kPointer`, the default
  pointer ([`cursor_type.mojom:7-13`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/cursor/mojom/cursor_type.mojom#L7-L13)).
- [`WinCursorFactory::GetCursorId`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/win/win_cursor_factory.cc#L39-L80)
  maps `kNull`/`kPointer` to `IDC_ARROW`, `kHand` to `IDC_HAND`, `kIBeam` to
  `IDC_IBEAM`, `kCross` to `IDC_CROSS`, `kWait` to `IDC_WAIT`, `kHelp` to
  `IDC_HELP`, resize types to `IDC_SIZEWE`/`IDC_SIZENS`/`IDC_SIZENESW`/
  `IDC_SIZENWSE`/`IDC_SIZEALL`, `kProgress` to `IDC_APPSTARTING`, and
  `kNoDrop`/`kNotAllowed` to `IDC_NO`. System cursors are loaded with
  `LoadCursor(nullptr, id)`
  ([lines 152-157](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/win/win_cursor_factory.cc#L152-L157)).
- [`HWNDMessageHandler::OnSetCursor`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/win/hwnd_message_handler.cc#L3047-L3097)
  handles `WM_SETCURSOR` by hit-test code. `HTCLIENT` applies the current view
  cursor (set through
  [`HWNDMessageHandler::SetCursor`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/win/hwnd_message_handler.cc#L1125-L1131)).
  `HTLEFT`/`HTRIGHT` -> `IDC_SIZEWE`; `HTTOP`/`HTBOTTOM` -> `IDC_SIZENS`;
  `HTTOPLEFT`/`HTBOTTOMRIGHT` -> `IDC_SIZENWSE`; `HTTOPRIGHT`/`HTBOTTOMLEFT`
  -> `IDC_SIZENESW`; `HTSIZE` -> `IDC_SIZENWSE`. Every other code, including
  `HTCAPTION`, `HTMINBUTTON`, `HTMAXBUTTON`, `HTCLOSE` and `HTSYSMENU`, uses
  `IDC_ARROW` ([lines 3059-3095](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/win/hwnd_message_handler.cc#L3059-L3095)).

### Frame, window controls and top edges

- [`BrowserFrameViewWin::NonClientHitTest`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L279-L395):
  points outside the frame view bounds return `HTNOWHERE` (lines 285-289), so
  the Windows native frame handles those hit tests. With the tab strip visible
  and the window restored, `top_border_thickness` is `kTabStripPadding = 6`
  DIPs (lines 295-298). The function computes
  [`GetHTComponentForFrame`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/window/frame_view.cc#L30-L72)
  but forwards only `HTTOP` when `!IsMaximized()` (lines 327-340); `HTTOP`
  becomes `IDC_SIZENS` in `OnSetCursor`.
- `GetHTComponentForFrame` returns `HTTOPLEFT`/`HTTOPRIGHT` for the top-corner
  strips (`resize_corner_width = 16 - FrameBorderThickness()`, lines 293 and
  300-303). Those values are not forwarded by `BrowserFrameViewWin`, so inside
  the client area those top-corner points fall through to the `BrowserView` or
  caption-button result (`HTCLIENT`, `HTCAPTION`, `HTMINBUTTON`,
  `HTMAXBUTTON` or `HTCLOSE`, all `IDC_ARROW`).
- When maximized/condensed, `FrameTopBorderThickness(false)` is `0` for the
  custom-drawn titlebar
  ([`browser_frame_view_win.cc:511-523`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L511-L523))
  and `IsMaximized()` suppresses the `HTTOP` return, so no Chromium top-band
  resize cursor is returned. Left/right/bottom resizing comes from the native
  non-client frame: `BrowserDesktopWindowTreeHostWin::GetClientAreaInsets`
  insets the client area by `frame_thickness` on left/right/bottom and by `0`
  at the top for a non-maximized window
  ([`browser_desktop_window_tree_host_win.cc:339-367`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_desktop_window_tree_host_win.cc#L339-L367)).
  `BrowserFrameViewWin::FrameBorderThickness()` returns `SM_CXSIZEFRAME` in
  DIPs when restored and `0` when maximized/fullscreen
  ([lines 485-490](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L485-L490))
  and feeds the corner width at line 302. Native-frame hit codes map per the
  `OnSetCursor` table above.
- [`BrowserView::NonClientHitTest`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_view.cc#L4703-L4917)
  treats unobscured tab-strip/titlebar space as `HTCAPTION`
  ([lines 4831-4847](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_view.cc#L4831-L4847)),
  and the toolbar and tab controls below the top margin as `HTCLIENT`
  ([lines 4888-4895](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_view.cc#L4888-L4895)).
  Both resolve to `IDC_ARROW` for the cursor.
- Caption buttons return `HTMINBUTTON`/`HTMAXBUTTON`/`HTCLOSE` from
  [`BrowserCaptionButtonContainer::NonClientHitTest`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_caption_button_container_win.cc#L93-L136)
  and therefore get `IDC_ARROW`. The DWM caption-button bounds are explicitly
  excluded from the resize hit test, with a **1-DIP top inset** so a narrow
  strip immediately above the buttons still exposes the resize border
  ([`browser_frame_view_win.cc:357-391`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L357-L391)).

### Cursor by region

| Region | Win32 cursor | Chromium behavior and source |
| --- | --- | --- |
| Frame UI default; toolbar buttons (back, forward, reload, home); omnibox leading icon; omnibox page-action icons; clear-all/content-setting icons; tab-search, new-tab, tab, tab-close; app-menu button and menu rows; caption buttons | `IDC_ARROW` | `View::GetCursor` default (`ui::Cursor()` -> `kNull` -> `kPointer` -> `IDC_ARROW`). `ToolbarButton` derives from `views::LabelButton` ([toolbar_button.h:51](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_button.h#L51)); `AppMenuButton` derives from `ToolbarButton` ([app_menu_button.h:31](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/app_menu_button.h#L31)); `PageActionView` derives from `IconLabelBubbleView`, which derives from `views::LabelButton` ([page_action_view.h:42](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/page_action/page_action_view.h#L42), [icon_label_bubble_view.h:45-46](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/location_bar/icon_label_bubble_view.h#L45-L46)); `Tab` derives from `TabSlotView` ([tab.h:67-72](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.h#L67-L72)); `MenuItemView` derives from `View` ([menu_item_view.h:82](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/controls/menu/menu_item_view.h#L82)). None overrides `GetCursor`. `WindowsCaptionButton` derives from `views::Button` ([windows_caption_button.cc:29-34](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/windows_caption_button.cc#L29-L34)). |
| Empty tab-strip / titlebar caption area | `IDC_ARROW` | `BrowserView::NonClientHitTest` returns `HTCAPTION`; `OnSetCursor` default is `IDC_ARROW`. |
| Top 6 DIPs of restored window with tab strip visible (outside caption buttons and corner strips) | `IDC_SIZENS` | `BrowserFrameViewWin::NonClientHitTest` returns `HTTOP` from the 6-DIP top band; `OnSetCursor` maps `HTTOP` to `IDC_SIZENS`. |
| Top-corner strips inside the client area | `IDC_ARROW` (except the 1-DIP strip above caption buttons) | `GetHTComponentForFrame` yields `HTTOPLEFT`/`HTTOPRIGHT`; `BrowserFrameViewWin` forwards only `HTTOP`, leaving the client or caption-button result. The 1-DIP top inset above the DWM caption-button bounds still returns the resize hit code ([lines 357-391](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_frame_view_win.cc#L357-L391)). |
| Left/right/bottom native frame | `IDC_SIZEWE`, `IDC_SIZENS`, `IDC_SIZENWSE`, `IDC_SIZENESW` | Native frame points return `HTNOWHERE` from `BrowserFrameViewWin`; Windows computes the hit code; `OnSetCursor` maps it per above. |
| Omnibox text area | `IDC_IBEAM` | `OmniboxViewViews` derives from `OmniboxContextMenuMixin<views::Textfield>` ([omnibox_view_views.h:82-85](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/omnibox/omnibox_view_views.h#L82-L85)); [`Textfield::GetCursor`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/controls/textfield/textfield.cc#L758-L766) returns `kIBeam`. The text view is 24 DIP high (`34 - 2*5`, y = location-bar top + 5) and clipped to exclude `height()/2 = 17` DIP at each rounded end ([`location_bar_view.cc:882-887`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/location_bar/location_bar_view.cc#L882-L887), [`:996-1004`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/location_bar/location_bar_view.cc#L996-L1004), [`:1506-1511`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/location_bar/location_bar_view.cc#L1506-L1511); constants at [`layout_constants.cc:62-65`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L62-L65), [`:90-91`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L90-L91)). |
| Omnibox selected text, hovered without a drag | `IDC_ARROW` | On Windows `PlatformStyle::kTextfieldUsesDragCursorWhenDraggable = !IS_MAC = true` ([platform_style.h:75-78](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/style/platform_style.h#L75-L78)). `Textfield::GetCursor` returns default `ui::Cursor()` (arrow) when `in_selection` is true and `drag_event` is false; during a `kMouseDragged` event it returns `kIBeam`. |
| Omnibox rounded endcaps, padding and background outside the text field | `IDC_ARROW` | `LocationBarView` does not override `GetCursor`; `location_bounds.Intersect(GetLocalBoundsWithoutEndcaps())` keeps the text view out of the 17-DIP endcaps. Clicks on the rest of the bar are forwarded to `omnibox_view_` ([`OnMousePressed`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/location_bar/location_bar_view.cc#L1937-L1949)), but the default cursor remains `IDC_ARROW`. |
| Web content link | `IDC_HAND` | UA stylesheet sets `a:-webkit-any-link { cursor: pointer; }` ([html.css:1849-1853](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/html/resources/html.css#L1849-L1853)). Blink's [`EventHandler::SelectCursor`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/input/event_handler.cc#L760-L766) maps `ECursor::kPointer` to `HandCursor()` -> `kHand` ([cursors.cc:47-48](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/platform/cursors.cc#L47-L48)) -> `IDC_HAND`. |
| Web content link while mouse-selecting text | `IDC_IBEAM` | `EventHandler::SelectCursor` returns the I-beam when `IsSelectingLink(result)` is true ([lines 548-562](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/input/event_handler.cc#L548-L562), [lines 760-766](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/input/event_handler.cc#L760-L766)). |
| Web content normal text / editable content / `cursor: auto` over text | `IDC_IBEAM` | `ECursor::kAuto` -> `SelectAutoCursor` -> `ShouldShowIBeamForNode` ([lines 564-573](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/input/event_handler.cc#L564-L573), [lines 837-845](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/input/event_handler.cc#L837-L845)): true for a text node that can start selection or is over a link, or for any editable node; `IBeamCursor()` is `kIBeam` ([cursors.cc:116-117](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/platform/cursors.cc#L116-L117)). |
| Web content default / non-text (`cursor: default`) | `IDC_ARROW` | `EventHandler::SelectCursor` returns `PointerCursor()` for `ECursor::kDefault` ([line 824](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/input/event_handler.cc#L824)); `PointerCursor()` is `CursorType::kPointer` ([cursors.cc:37-40](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/platform/cursors.cc#L37-L40)) -> `IDC_ARROW`. Blink `PointerCursor` is the arrow, not the hand. |
| Views link (`views::Link`) in browser UI | `IDC_HAND`; disabled: `IDC_ARROW` | [`Link::GetCursor`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/controls/link.cc#L83-L88) returns `kHand` when `GetEnabledInViewsSubtree()` is true, otherwise default `ui::Cursor()` (`IDC_ARROW`). |

### Blood Desktop implementation notes and limitations

Blood implements the Win32 cursor policy in `desktop/ui/buttons.c` (`refresh_cursor`,
`page_cursor_id`, `frame_hit`, `shell_address_bounds`, `shell_page_cursor`);
the page CSS cursor query is in `desktop/src/browser.rs` (`cursor_expression`,
`cursor_keyword`, `cursor_code`, `CursorState`) and `desktop/ui/main.blood`.
The specs above are the Chromium reference; Blood's current differences are:

- **Frame controls match the default arrow rule.** `refresh_cursor` selects
  `IDC_ARROW` for everything outside the address field rectangle and the page
  rectangle. Tabs, tab close, tab list, new tab, toolbar buttons, omnibox
  icons, the app menu and menu rows therefore stay on the arrow, matching
  Chromium's default Views cursor. Non-client hit codes are delegated to
  `DefSubclassProc` from the `WM_SETCURSOR` subclass, so Windows supplies the
  resize/caption cursors.
- **Address field bounds and selection.** Blood passes the laid-out rectangle of
  the `url` text field (28 DIP high in `main.blood`) to `shell_address_bounds`:
  the full rectangle remains the double-click area, while the `IDC_IBEAM`
  cursor is limited to the centered 24-DIP text view. Chromium's text view is 24 DIP
  high (`y+5..y+29` in the 34-DIP location bar) and switches to `IDC_ARROW`
  over selected text on Windows. Blood does not implement the selected-text
  arrow exception.
- **Popups suppress the address and page cursor regions.** `main.blood` calls
  `Controller.address_bounds(...)` and `Controller.page_cursor(...)` with the
  live rectangles only while `s.popup == 0`; when any Blood menu or popup is
  open, both regions become `(0, 0, 0, 0)` and `refresh_cursor` falls back to
  `IDC_ARROW`.
- **Capture freezes the cursor.** `refresh_cursor` returns immediately while
  `GetCapture()` is non-null; for `HTCLIENT`, `WM_SETCURSOR` returns `TRUE`
  without changing the cursor during a captured drag.
- **Top corners differ.** `frame_hit` returns `HTTOPLEFT`/`HTTOPRIGHT` for the
  16-DIP top corners (and `HTLEFT`/`HTRIGHT`/`HTBOTTOM*` on the outer frame),
  so Windows shows diagonal resize cursors there. Chromium's
  `BrowserFrameViewWin::NonClientHitTest` forwards only `HTTOP` from the
  client region; its top-corner client points return the `BrowserView` result.
- **Page cursor is a computed-style approximation, not Blink's hit test.**
  `cursor_expression` evaluates
  `document.elementFromPoint(x, y)` and reads
  `getComputedStyle(element).cursor`; `cursor_code` maps only a subset of CSS
  keywords:
  - `text` and `vertical-text` -> `IDC_IBEAM`;
  - `pointer` -> `IDC_HAND`;
  - `ew-resize`, `e-resize`, `w-resize`, `col-resize` -> `IDC_SIZEWE`;
  - `ns-resize`, `n-resize`, `s-resize`, `row-resize` -> `IDC_SIZENS`;
  - `crosshair` -> `IDC_CROSS`; `wait` -> `IDC_WAIT`;
    `not-allowed`/`no-drop` -> `IDC_NO`; `move`/`all-scroll` -> `IDC_SIZEALL`;
  - `nwse-resize`, `nw-resize`, `se-resize` -> `IDC_SIZENWSE`;
    `nesw-resize`, `ne-resize`, `sw-resize` -> `IDC_SIZENESW`;
  - `help` -> `IDC_HELP`; `progress` -> `IDC_APPSTARTING`;
  - everything else, including `auto`, `default`, `none`, unknown keywords and
    empty values -> `IDC_ARROW`.
- **Resulting page-cursor differences from Chromium:**
  - Ordinary selectable HTML text has computed `cursor: auto`; Blood shows
    `IDC_ARROW`, while Chromium's `SelectAutoCursor` returns `IDC_IBEAM`
    (`ShouldShowIBeamForNode`).
  - A `cursor: pointer` link remains `IDC_HAND` while the mouse is selecting its
    text; Chromium returns the I-beam via `IsSelectingLink`.
  - `cursor: none` becomes `IDC_ARROW` in Blood; Chromium returns
    `CursorType::kNone`, which removes the pointer.
  - Custom `url(...)` cursor images are not rendered. Blood skips `url(...)`
    segments and uses the trailing keyword, or `IDC_ARROW` if there is none;
    Chromium supports custom cursor bitmaps (with a 128-DIP maximum,
    [`Cursor::AreDimensionsValidForWeb`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/cursor/cursor.cc#L93-L108),
    [`event_handler.cc:702`](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/third_party/blink/renderer/core/input/event_handler.cc#L702)).
  - Distinct cursors for `vertical-text`, `col-resize`, `row-resize`, `grab`,
    `grabbing`, `zoom-in`, `zoom-out`, `copy`, `alias`, `context-menu` are not
    reproduced; Blood either substitutes the mapped cursor above or uses the
    arrow.
  - Page CSS is sampled on pointer movement through CDP, at most one query in
    flight and at most one per `CURSOR_INTERVAL = 20 ms`; a CSS cursor change
    while the pointer is stationary is not queried until the pointer moves
    again.
- **Test coverage.** `tests/windows-cursors.py` is an optional live Win32 test
  (requires pywin32 and an interactive desktop). It checks the system I-beam over
  the address field, the arrow over page information/toolbar/tab, the horizontal
  resize cursor on the left resize border, and, in a page, the hand over a link,
  I-beam over a text input, crosshair for `cursor: crosshair`, the arrow for
  `cursor: default`, and the arrow back over the frame toolbar. The differences
  listed above are not covered by that test.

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
