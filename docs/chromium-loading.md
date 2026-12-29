# Chromium loading throbber, favicon transitions, and reload/stop button

Reference for Chromium **159.0.8154.113** at revision
[`d5259508ce2741a8a95a777bc5322901f84ffbf2`](https://github.com/chromium/chromium/tree/d5259508ce2741a8a95a777bc5322901f84ffbf2).
Every link below is pinned to that revision.

All links use the same revision prefix:
`BASE = https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/`.

## Scope and defaults

Windows desktop, LTR, non-touch (`touch_ui == false`), normal browser window,
default features. Values are DIPs unless noted.

The default feature state is the one that matters for reproducing stock Chrome:

| Feature | Default | Effect on this area | Source |
| --- | --- | --- | --- |
| `features::kInitialWebUI` (content) | disabled | `IsWebUIReloadButtonEnabled()` is false, so the native views `ReloadButton` is created instead of the WebUI reload control | [definition](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/content/public/common/content_features.cc#L586), [gate](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/ui_features.cc#L451-L455), [toolbar creation](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_view.cc#L451-L459) |
| `features::kToolbarGlowUp` | disabled | no animated Lottie reload/stop icon; the vector icon is swapped directly | [definition and params](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/ui_features.cc#L116-L130), [gate](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/ui_features.cc#L164-L170) |
| `features::kDesktopGlowUp` | disabled | does not enable the two features above | [definition](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/ui_base_features.cc#L510) |
| `features::kRoundedIcons` | disabled | `IsRoundedIconsEnabled()` is false, so the `*OldIcon` vector icons are used | [definition](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/ui_base_features.cc#L516), [getter](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/base/ui_base_features.cc#L552-L554) |
| Rich animations | Windows setting | `RichAnimationDuration(d)` returns `d` only when rich animations are enabled, otherwise zero | [RichAnimationDuration](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/animation.cc#L107-L116), [Windows implementation](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/animation_win.cc#L35-L54) |

On Windows `Animation::ShouldRenderRichAnimationImpl()` returns
`!prefers_reduced_motion_` when `SystemParametersInfo(SPI_GETCLIENTAREAANIMATION)`
succeeds (otherwise `!base::win::IsCurrentSessionRemote()`), and
`UpdatePrefersReducedMotion()` sets `prefers_reduced_motion_ = !win_anim_enabled`:
[animation_win.cc:35-54](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/animation_win.cc#L35-L54).
The tab throbber itself does **not** go through `RichAnimationDuration`.

## 1. Loading state model

### 1.1 `tabs::TabNetworkState`

Four states are defined in
[components/tabs/public/tab_network_state.h:16-21](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/components/tabs/public/tab_network_state.h#L16-L21):

| State | Meaning (comment in source) |
| --- | --- |
| `kNone` | No network activity |
| `kWaiting` | Waiting for a connection |
| `kLoading` | Connected, transferring data |
| `kError` | Encountered a network error |

`TabNetworkStateForWebContents()` computes it as follows
([tab_network_state.cc:13-27](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/components/tabs/impl/tab_network_state.cc#L13-L27)):

1. If `!contents->ShouldShowLoadingUI()`: return `kError` when the last
   committed `NavigationEntry` has `PAGE_TYPE_ERROR`, otherwise `kNone`.
2. If `contents->IsWaitingForResponse()`: return `kWaiting`.
3. Otherwise return `kLoading`.

### 1.2 Where the tab gets its data

`TabData::FromTabInterface()` fills the fields consumed by `TabIcon`
([tab_data.cc:35-54](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_data.cc#L35-L54)):

- `network_state = tab_ui_helper->GetTabNetworkState()` →
  `tabs::TabNetworkStateForWebContents(tab().GetContents())`
  ([tab_ui_helper.cc:445-447](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tab_ui_helper.cc#L445-L447)).
- `should_hide_throbber = tab_ui_helper->ShouldHideThrobber()`.
- `should_render_loading_title`, `should_display_favicon`, `favicon`,
  `should_themify_favicon`, `is_monochrome_favicon`, `is_crashed`,
  `should_show_discard_status`.

`ShouldHideThrobber()` is true for a background tab produced by session restore
until it has been active at least once
([tab_ui_helper.cc:253-258](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tab_ui_helper.cc#L253-L258)):

```cpp
return created_by_session_restore_ && !was_active_at_least_once_;
```

`created_by_session_restore_` is cleared in `DidStopLoading()` after the initial
navigation ([tab_ui_helper.cc:341-342](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tab_ui_helper.cc#L341-L342)).
With `tabs::kSessionRestoreShowThrobberOnVisible` enabled, becoming visible also
calls `SetWasActiveAtLeastOnce()`
([tab_ui_helper.cc:344-352](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tab_ui_helper.cc#L344-L352)).

### 1.3 When the throbber shows

In `TabIcon`, `NetworkStateIsAnimated()` is
([tab_icon.cc:55-58](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L55-L58)):

```cpp
return network_state != tabs::TabNetworkState::kNone &&
       network_state != tabs::TabNetworkState::kError;
```

So **both `kWaiting` and `kLoading` animate**; `kNone` and `kError` do not.
`GetShowingLoadingAnimation()` additionally checks the inhibit flag
([tab_icon.cc:168-174](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L168-L174)):

```cpp
if (inhibit_loading_animation_) {
  return false;
}
return NetworkStateIsAnimated(network_state_);
```

`inhibit_loading_animation_` is assigned from `data.should_hide_throbber` in
`TabIcon::SetData()` ([tab_icon.cc:121-133](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L121-L133)).
Unit tests cover `kWaiting`/`kLoading`/`kNone`, `should_hide_throbber`, layer
painting and drag toggling in
[TabTest.LayeredThrobber, tab_unittest.cc:552-666](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_unittest.cc#L552-L666).

### 1.4 Loading title

In `Tab::OnTabDataChanged()`, when `data_.should_render_loading_title` is true
([tab.cc:1585-1591](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.cc#L1585-L1591)):

```cpp
if (data_.should_render_loading_title) {
  title = icon_->GetShowingLoadingAnimation()
              ? l10n_util::GetStringUTF16(IDS_TAB_LOADING_TITLE)
              : CoreTabHelper::GetDefaultTitle();
} else {
  title = WindowMetadataController::FormatTitleForDisplay(title);
}
```

`IDS_TAB_LOADING_TITLE` is the literal `Loading...`
([generated_resources.grd:487-489](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/app/generated_resources.grd#L487-L489)).
`should_render_loading_title` itself is `GetTitle().empty() && !GetVisibleURL().SchemeIs(kChromeUIUntrustedScheme)`
([tab_ui_helper.cc:166-169](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tab_ui_helper.cc#L166-L169)).

### 1.5 Animation clock

The tab throbber is stepped by a `BrowserView` timer rather than by the
compositor:

- `BrowserView::UpdateLoadingAnimations(is_visible)` computes
  `should_animate = is_visible && browser_->GetTabStripModel()->TabsNeedLoadingUI()`,
  records `loading_animation_start_ = base::TimeTicks::Now()`, and starts a
  `base::RepeatingTimer` with
  `kAnimationUpdateInterval = base::Milliseconds(30)`
  ([browser_view.cc:1957-1997](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_view.cc#L1957-L1997)).
- `TabsNeedLoadingUI()` returns true if any tab's `WebContents` has
  `ShouldShowLoadingUI()`
  ([tab_strip_model.cc:1445-1453](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/tabs/tab_strip_model.cc#L1445-L1453)).
- `BrowserView::LoadingAnimationTimerCallback()` calls
  `LoadingAnimationCallback(Now())`, which calls
  `tab_strip_view()->UpdateLoadingAnimations(timestamp - loading_animation_start_)`
  and also updates the window-icon throbber via
  `GetFrameView()->UpdateThrobber(web_contents && web_contents->IsLoading())`
  when `ShouldShowWindowIcon()`
  ([browser_view.cc:5407-5428](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_view.cc#L5407-L5428)).
- `TabStrip::UpdateLoadingAnimations(elapsed_time)` calls
  `tab_at(i)->StepLoadingAnimation(elapsed_time)` for every tab
  ([tab_strip.cc:1323-1327](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#L1323-L1327)).
- `Tab::StepLoadingAnimation(elapsed_time)` forwards to
  `icon_->StepLoadingAnimation(elapsed_time)` and refreshes
  `icon_->SetCanPaintToLayer(controller_->CanPaintThrobberToLayer())`
  ([tab.cc:1120-1132](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.cc#L1120-L1132)).
- `TabIcon::StepLoadingAnimation(const base::TimeDelta& /*elapsed_time*/)`
  ignores the argument and only calls `SchedulePaint()` when
  `GetShowingLoadingAnimation()` is true
  ([tab_icon.cc:192-196](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L192-L196)).
  The actual phase comes from `clock_->NowTicks() - loading_animation_start_time_`,
  where the per-tab start time is lazily set on the first paint of a loading
  state ([tab_icon.cc:340-353](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L340-L353)).

When loading transitions on→off, `TabIcon::SetData()` resets
`loading_animation_start_time_ = base::TimeTicks()` so the next load starts at
phase zero ([tab_icon.cc:135-145](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L135-L145)).

## 2. Tab icon geometry and throbber painting

### 2.1 Sizes

- `gfx::kFaviconSize = 16`
  ([favicon_size.h:13](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/favicon_size.h#L13)).
- `TabIcon` has an empty border of `kAttentionIndicatorRadius = 3` on all four
  sides, so its preferred size is `16 + 3 + 3 = 22 × 22` DIPs
  ([tab_icon.cc:52-53](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L52-L53),
  [tab_icon.cc:98-104](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L98-L104)).
- In `Tab::Layout()`, the icon's bounds are positioned at the tab contents left
  (or centered for narrow/pinned cases), expanded by the icon's insets, and
  resized to `icon_->GetPreferredSize()` (22 × 22):
  [tab.cc:517-536](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.cc#L517-L536).
  The tab's own border is `tab_style_views()->GetContentsInsets()`
  ([tab.cc:1266](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab.cc#L1266)).
- `TabIcon::OnPaint()` therefore sees contents bounds `(3, 3, 16, 16)` and
  builds `icon_bounds` of width/height
  `min(16, contents_bounds.width/height)` = 16 × 16 at
  `x = GetMirroredXWithWidthInView(contents_bounds.x(), 16)` (3 in LTR) and
  `y = contents_bounds.y() + int(contents_bounds.height() * hiding_fraction_)`
  (3 normally; `hiding_fraction_` is only non-zero during the crash animation)
  ([tab_icon.cc:227-240](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L227-L240)).

### 2.2 Paint order

`TabIcon::OnPaint()` draws
([tab_icon.cc:242-254](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L242-L254)):

1. If **not** showing the loading animation, and the attention indicator is on,
   and not showing the crashed favicon: `PaintAttentionIndicatorAndIcon()`.
2. Else if the discard indicator is shown: `PaintDiscardRingAndIcon()`.
3. Else: `MaybePaintFavicon()`.
4. If showing the loading animation: `PaintLoadingAnimation(canvas, icon_bounds)`
   last, i.e. the spinner is drawn **on top of** whatever favicon was painted.

The attention indicator is therefore suppressed while loading.

### 2.3 Stroke, arc geometry and color

`TabIcon::PaintLoadingAnimation()` is
([tab_icon.cc:340-353](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L340-L353)):

```cpp
const SkColor spinning_color = views::GetCascadingAccentColor(this);
const base::TimeTicks current_time = clock_->NowTicks();
if (loading_animation_start_time_.is_null()) {
  loading_animation_start_time_ = current_time;
}
gfx::PaintThrobberSpinningWithSweepEasedIn(
    canvas, bounds, spinning_color,
    current_time - loading_animation_start_time_,
    kLoadingAnimationStrokeWidthDp);
```

with `kLoadingAnimationStrokeWidthDp = 2` (DIP)
([tab_icon.cc:53](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L53)).

`PaintThrobberSpinningWithSweepEasedIn()` computes
`CalculateThrobberSpinningState(elapsed_time, /*sweep_keyframe_offset=*/1)` and
passes the result to `PaintThrobberSpinningWithState()`
([paint_throbber.cc:136-147](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L136-L147)).

`PaintArc()` draws the arc as follows
([paint_throbber.cc:34-65](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L34-L65)):

- `stroke_width` is the explicit 2 DIP passed by `TabIcon`; the default formula
  when no width is supplied is (for completeness)
  `bounds.width() < 28 ? 3.0 - (28 - bounds.width()) / 16.0 : (bounds.width() + 8) / 12.0`
  ([paint_throbber.cc:40-47](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L40-L47)).
- `oval = bounds` inset by `inset = ceil(stroke_width / 2.0)` → `ceil(1.0) = 1`
  DIP on every side. For the 16 × 16 DIP `icon_bounds`, the arc circle is
  therefore **14 × 14 DIP**, centered at the favicon center (view-local center
  `(11, 11)` in the 22 × 22 DIP icon view)
  ([paint_throbber.cc:48-52](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L48-L52)).
- Path: `SkPathBuilder().arcTo(RectToSkRect(oval), start_angle, sweep, true)`
  (start and sweep in degrees; positive sweep is clockwise).
- Paint flags: `setColor(color)`, `setStrokeCap(kRound_Cap)`,
  `setStrokeWidth(2)`, `setStyle(kStroke_Style)`, `setAntiAlias(true)`;
  drawn with `canvas->DrawPath()`.

#### Color

`views::GetCascadingAccentColor(view)` is
([cascading_property.cc:78-86](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/cascading_property.cc#L78-L86)):

```cpp
const SkColor default_color =
    view->GetColorProvider()->GetColor(ui::kColorFocusableBorderFocused);
const SkColor background_color = GetCascadingBackgroundColor(view);
return color_utils::BlendForMinContrast(
           default_color, background_color, std::nullopt,
           color_utils::kMinimumVisibleContrastRatio)
    .color;
```

- `kMinimumVisibleContrastRatio = 3.0f`
  ([color_utils.h:41](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/color_utils.h#L41)).
- `GetCascadingBackgroundColor(view)` returns the cascading background or
  `ui::kColorWindowBackground`
  ([cascading_property.cc:71-76](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/cascading_property.cc#L71-L76)).
  `TabStrip` sets the cascading background to `kColorToolbar`
  ([tab_strip.cc:1189-1190](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab_strip.cc#L1189-L1190)).
- `BlendForMinContrast()` first replaces `default_foreground` with
  `GetResultingPaintColor(default_foreground, background)`; if
  `GetContrastRatio(...) >= contrast_ratio` it returns that color unchanged.
  Otherwise it binary-searches the smallest alpha at which
  `AlphaBlend(target_foreground, default_foreground, alpha)` reaches the
  contrast ratio, where `target_foreground` defaults to
  `GetColorWithMaxContrast(background)`
  ([color_utils.cc:646-681](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/color_utils.cc#L646-L681)).

In the default (non-custom-theme, non-high-contrast) Windows Chrome color
configuration:

- Material overrides are applied because
  `ShouldApplyChromeMaterialOverrides(key)` is `!key.custom_theme && !ShouldApplyHighContrastColors(key)`
  ([chrome_color_provider_utils.cc:159-165](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/chrome_color_provider_utils.cc#L159-L165)),
  and `AddMaterialUiColorMixer` is added unconditionally
  ([color_mixers.cc:25-44](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/color_mixers.cc#L25-L44)).
- `kColorFocusableBorderFocused = kColorSysStateFocusRing`
  ([material_ui_color_mixer.cc:80](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/material_ui_color_mixer.cc#L80)).
- `kColorToolbar = kColorSysBase`
  ([material_chrome_color_mixer.cc:545](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/material_chrome_color_mixer.cc#L545)).
- `kColorSysStateFocusRing`: light `kColorRefPrimary40`, dark
  `kColorRefPrimary80`
  ([sys_color_mixer.cc:287-288](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/sys_color_mixer.cc#L287-L288));
  values `#0B57D0` and `#A8C7FA`
  ([ref_color_mixer.cc:35](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/ref_color_mixer.cc#L35),
  [ref_color_mixer.cc:39](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/ref_color_mixer.cc#L39)).
- `kColorSysBase`: light `kColorRefNeutral100`, dark `kColorRefNeutral25`
  ([sys_color_mixer.cc:246](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/sys_color_mixer.cc#L246)); values
  `#FFFFFF` and `#363840`
  ([ref_color_mixer.cc:106](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/ref_color_mixer.cc#L106),
  [ref_color_mixer.cc:121](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/ref_color_mixer.cc#L121)).

WCAG contrast of those default pairs is **6.386**
(`#0B57D0` on `#FFFFFF`) for light and **6.799**
(`#A8C7FA` on `#363840`) for dark. Both exceed the 3.0 minimum, so
`BlendForMinContrast` returns the default color unchanged:
**light throbber `#0B57D0`, dark throbber `#A8C7FA`**. (Computed from the
standard relative-luminance formula; custom themes, high contrast and dynamic
colors can change the inputs.)

When material overrides do **not** apply, `ui_color_mixer.cc` sets
`kColorFocusableBorderFocused = kColorItemHighlight`
([ui_color_mixer.cc:78](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/ui_color_mixer.cc#L78)),
which is `PickGoogleColor(kColorAccent, kColorPrimaryBackground, kMinimumVisibleContrastRatio, 5.0f)`
([core_default_color_mixer.cc:50-52](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/core_default_color_mixer.cc#L50-L52)).
The same function is used for the attention dot
([tab_icon.cc:308-311](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L308-L311)).

## 3. Throbber motion: exact constants and formulas

All constants are in `ui/gfx/paint_throbber.cc`
([paint_throbber.cc:24-32](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L24-L32)):

| Constant | Value |
| --- | --- |
| `kMaxArcSize` | `270` degrees |
| `kArcTime` | `base::Seconds(2.0 / 3.0)` = 666.666… ms |
| `kRotationTime` | `base::Milliseconds(1568)` |
| `kMinSweepLength` | `5.0` degrees (local constant in the state function) |

Given `elapsed_time = now - loading_animation_start_time_` and
`sweep_keyframe_offset = 1` (the `WithSweepEasedIn` variant; a 1-to-1
equivalent of Chromium's Material spinner, starting collapsed and growing):

1. **Start angle** (degrees, integer-rounded by `base::ClampRound`):
   `start_angle = 270 + round(elapsed_time / 1568 ms * 360)`
   ([paint_throbber.cc:117-124](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L117-L124)).
2. **Sweep keyframe**:
   `elapsed_ratio = elapsed_time / (2/3 s) + 1`;
   `sweep_frame = floor(elapsed_ratio)`;
   `arc_progress = elapsed_ratio - sweep_frame`
   ([paint_throbber.cc:76-79](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L76-L79)).
3. **Sweep**:
   `sweep = 270 * E(arc_progress)` where `E = Tween::CalculateValue(Tween::FAST_OUT_SLOW_IN, x)`.
   If `sweep_frame % 2 == 0`, subtract 270
   ([paint_throbber.cc:80-85](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L80-L85)).
4. **Minimum sweep 5°** ([paint_throbber.cc:87-96](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L87-L96)):
   - if `0.0 <= sweep < 5.0`: `start_angle -= (5.0 - sweep); sweep = 5.0`
   - else if `-5.0 < sweep <= 0.0`: `start_angle += (-5.0 - sweep); sweep = -5.0`
5. **Rotation keyframe**:
   `rot_keyframe = (sweep_frame / 2) % 4` (integer division);
   `start_angle += rot_keyframe * 270`
   ([paint_throbber.cc:98-104](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L98-L104)).
6. **Draw** the arc with `start_angle` and `sweep` using the path/pen above.

The easing curve is `Tween::FAST_OUT_SLOW_IN = gfx::CubicBezier(0.4, 0, 0.2, 1)`
([tween.cc:82-85](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#L82-L85)).
The same curve is the comment's "cubic-bezier(0.4, 0.0, 0.2, 1)" at
[paint_throbber.cc:80](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber.cc#L80).
`Tween::CalculateValue()` dispatches to that cubic-bezier solver
([tween.cc:31-35](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#L31-L35)).

### 3.1 Sampled timeline (`sweep_keyframe_offset = 1`)

Computed by evaluating the formulas above; `start` and `sweep` are degrees.

| elapsed | start angle | sweep angle | arc diameter | stroke |
| ---: | ---: | ---: | ---: | ---: |
| 0 ms | 265.0 | 5.00 | 14 DIP | 2 DIP |
| 100 ms | 293.0 | 17.81 | 14 DIP | 2 DIP |
| 200 ms | 316.0 | 99.17 | 14 DIP | 2 DIP |
| 333.333 ms | 347.0 | 209.40 | 14 DIP | 2 DIP |
| 400 ms | 362.0 | 236.51 | 14 DIP | 2 DIP |
| 500 ms | 385.0 | 259.03 | 14 DIP | 2 DIP |
| 666.667 ms | 693.0 | -270.00 | 14 DIP | 2 DIP |
| 800 ms | 724.0 | -233.83 | 14 DIP | 2 DIP |
| 1000 ms | 770.0 | -60.60 | 14 DIP | 2 DIP |
| 1333.333 ms | 841.0 | -5.00 | 14 DIP | 2 DIP |
| 1568 ms | 900.0 | 136.35 | 14 DIP | 2 DIP |

The sweep is cyclic with period `2 * kArcTime = 4/3 s` (the keyframe parity
subtracts 270 every other 2/3 s), while the start angle advances one full turn
every 1568 ms plus the 270° steps from `rot_keyframe`.

### 3.2 Verification against Chromium's unit tests

The formulas reproduce the expectations in
[ui/gfx/paint_throbber_unittest.cc:12-15](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber_unittest.cc#L12-L15)
(`kEpsilon = base::Seconds(0.0001)`,
`kSweepAnimationInterval = base::Seconds(2.0 / 3.0)`,
`kSpinnerAnimationInterval = base::Milliseconds(392)`):

- `ThrobberSpinningStateSweepAnglesWithKeyframeOffset`
  ([lines 47-64](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber_unittest.cc#L47-L64)):
  `t=0 → 5`, `2/3 s-ε → 270`, `2/3 s → -270`, `4/3 s-ε → -5`, `4/3 s → 5`.
- `ThrobberSpinningStateStartAngleWithKeyframeOffset`
  ([lines 80-108](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/paint_throbber_unittest.cc#L80-L108)):
  `t=0 → 265`, `392 ms → 360`, `784 ms → 720`, `1176 ms → 810`,
  `1568 ms → 900`, `1960 ms → 990`, `2352 ms → 1350`, `2744 ms → 1440`,
  `3136 ms → 1530`.

Evaluating the algorithm at those timestamps gives exactly those values (the
sweep/start pairs checked above).

## 4. Waiting vs loading, and favicon transitions

### 4.1 Painting rules per state

`TabIcon::MaybePaintFavicon()` decides whether the favicon is drawn under the
throbber ([tab_icon.cc:371-389](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L371-L389)):

```cpp
if (GetShowingLoadingAnimation()) {
  // Never paint the favicon during the waiting animation.
  if (network_state_ == tabs::TabNetworkState::kWaiting) {
    return;
  }
  // Don't paint the default favicon while we're still loading.
  if (!GetNonDefaultFavicon()) {
    return;
  }
}
```

`GetNonDefaultFavicon()` is
`!favicon_.IsEmpty() && favicon_ != favicon::GetDefaultFaviconModel(kColorTabBackgroundActiveFrameActive)`
([tab_icon.cc:449-453](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L449-L453)).

| State | Throbber | Favicon under throbber | Tab title (when title is empty) |
| --- | --- | --- | --- |
| `kNone` | no | normal, full 16 DIP | default title |
| `kError` | no (not animated) | normal, full 16 DIP | default title |
| `kWaiting` | yes, same spinner | **never painted** | `Loading...` |
| `kLoading` | yes, same spinner | painted only if it is a **non-default** favicon, clipped to the loading circle | `Loading...` |
| any, with `should_hide_throbber` | no | normal, full 16 DIP | default title (`CoreTabHelper::GetDefaultTitle()`) |

There is no separate waiting spinner or waiting color in this revision:
`TabIcon::PaintLoadingAnimation()` uses the same
`PaintThrobberSpinningWithSweepEasedIn()` call and the same
`GetCascadingAccentColor()` for `kWaiting` and `kLoading`. The only state
difference is in `MaybePaintFavicon()` (waiting hides the favicon; loading keeps
a non-default favicon) and the title check.

### 4.2 Favicon size/clip transition

While the icon is animating, or a loading animation is showing, or the discard
ring is shown, `MaybePaintFavicon()` clips the favicon to a circle and scales it
to fit ([tab_icon.cc:391-438](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L391-L438)):

- `kInitialFaviconInsetDp = 1 + kLoadingAnimationStrokeWidthDp = 3`
  ([lines 396-398](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L396-L398)).
- Initial clip diameter:
  `kInitialFaviconDiameterDp = 16 - 2 * 3 + (discard_visible ? 2 * increased_discard_indicator_radius_ : 0)`
  → **10 DIP** normally (12 DIP when the discard indicator adds 2; see
  `kIncreasedDiscardIndicatorRadiusDp = 2`,
  [tab_icon.h:224](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.h#L224))
  ([lines 399-402](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L399-L402)).
- Final clip diameter:
  `kFinalFaviconDiameterDp = sqrt(2) * 16 = 22.6274...` DIP — a circle
  circumscribing the 16 × 16 square
  ([lines 403-405](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L403-L405)).
- Clip path: `SkPath::Circle(center, diameter / 2)` where `center` is the center
  of the 16 × 16 `icon_bounds`, clipped with anti-aliasing
  ([lines 416-418](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L416-L418)).
- Favicon scale and offset:
  `offset = (16 - min(diameter, 16)) / 2`,
  `scale = min(diameter, 16) / 16`, applied around the bounds center
  ([lines 419-433](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L419-L433)).
  With `diameter = 10`, the visible favicon is `10/16 = 0.625` scale (10 DIP
  wide). Once `diameter >= 16`, scale saturates at 1.0 and only the clip circle
  keeps growing to reveal the square's corners.

The animation value comes from `favicon_size_animation_`, a
`gfx::SlideAnimation` ([tab_icon.h:191-195](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.h#L191-L195)).
Its defaults are `tween_type_ = Tween::EASE_OUT`, `slide_duration_ = 120 ms`,
`dampening_value_ = 1.0`, initial `value_current_ = 0`
([slide_animation.h:108-124](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/slide_animation.h#L108-L124)).
`TabIcon` overrides the duration to
`gfx::Animation::RichAnimationDuration(base::Milliseconds(250))` whenever the
animated/not-animated status changes
([tab_icon.cc:502-515](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L502-L515),
also for discard at
[lines 467-498](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L467-L498)).

`SetNetworkState()` logic
([tab_icon.cc:502-515](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L502-L515)):

```cpp
const bool was_animated = NetworkStateIsAnimated(network_state_);
network_state_ = network_state;
const bool is_animated = NetworkStateIsAnimated(network_state_);
if (was_animated != is_animated) {
  favicon_size_animation_.SetSlideDuration(
      gfx::Animation::RichAnimationDuration(base::Milliseconds(250)));
  if (was_animated && GetNonDefaultFavicon()) {
    favicon_size_animation_.Show();
  } else {
    favicon_size_animation_.Hide();
  }
}
```

Consequences:

- **Loading starts from idle on a fresh tab** (`value_current_` is 0):
  `Hide()` has start == end == 0, so no size animation runs. The favicon is
  immediately clipped/scaled to the 10 DIP loading circle
  ([slide_animation.cc:53-72](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/slide_animation.cc#L53-L72)).
- **Loading starts again after a previous load** (value is 1): `Hide()` runs
  250 ms from 1 to 0, shrinking the non-default favicon from the full square to
  the 10 DIP circle while the spinner appears.
- **Loading ends with a non-default favicon**:
  `was_animated && GetNonDefaultFavicon()` is true → `Show()` runs 250 ms from
  0 to 1; the clip circle grows from 10 DIP to 22.627 DIP and the favicon from
  0.625 scale to 1.0.
- **Loading ends with the default favicon**: `Hide()` is called, which does not
  create an animation from 0; the default favicon appears immediately at full
  size.
- While `kWaiting`, the favicon is not painted at all even if it is non-default,
  so the size animation is invisible for that state.

#### Double easing formula

`SlideAnimation::AnimateToState()` first applies its own default tween
`tween_type_ = Tween::EASE_OUT` to the linear progress,
`value_current_ = value_start_ + (value_end_ - value_start_) * EASE_OUT(state)`
([slide_animation.cc:75-88](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/slide_animation.cc#L75-L88)),
where `EASE_OUT(x) = 1 - (1 - x)^2`
([tween.cc:71-72](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#L71-L72)).
`MaybePaintFavicon()` then applies `Tween::EASE_IN` to that value again:
`diameter = FloatValueBetween(CalculateValue(EASE_IN, slide_value), 10, 16 * sqrt(2))`,
with `EASE_IN(v) = v^2`
([tab_icon.cc:407-415](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L407-L415),
[tween.cc:36-37](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#L36-L37)).
So for linear time fraction `t ∈ [0, 1]` during a 250 ms `Show()`:

```text
slide(t)   = 1 - (1 - t)^2            // SlideAnimation EASE_OUT
ease(t)    = slide(t)^2               // TabIcon EASE_IN
diameter(t)= 10 + (16*sqrt(2) - 10) * ease(t) = 10 + 12.627417 * ease(t)
scale(t)   = min(diameter(t), 16) / 16
offset(t)  = (16 - min(diameter(t), 16)) / 2
```

Sampled values (250 ms duration):

| time | slide | ease = slide² | clip diameter (DIP) | favicon scale |
| ---: | ---: | ---: | ---: | ---: |
| 0 ms | 0.0000 | 0.0000 | 10.0000 | 0.6250 |
| 50 ms | 0.3600 | 0.1296 | 11.6365 | 0.7273 |
| 100 ms | 0.6400 | 0.4096 | 15.1722 | 0.9483 |
| 125 ms | 0.7500 | 0.5625 | 17.1029 | 1.0000 |
| 187.5 ms | 0.9375 | 0.8789 | 21.0983 | 1.0000 |
| 250 ms | 1.0000 | 1.0000 | 22.6274 | 1.0000 |

The favicon reaches full 16 DIP scale when `diameter = 16`, i.e.
`ease = 6 / 12.627417 = 0.475157`, `slide = 0.689316`, `t = 0.4427`
(about **110.7 ms** into the 250 ms animation); after that only the clip circle
expands to reveal the corners.

### 4.3 Favicon image changes

`TabIcon::SetIcon()` only detects equality, assigns `favicon_`, sets
`should_themify_favicon_` and calls `UpdateThemedFavicon()`
([tab_icon.cc:455-465](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L455-L465)),
which rasterizes/re-themes the image and calls `SchedulePaint()`
([tab_icon.cc:586-603](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L586-L603)).
There is **no cross-fade between two favicon images**; the only favicon
transition during loading is the size/clip animation described above. (The
crash animation and discard ring are separate `TabIcon` animations, listed in
§4.4.)

### 4.4 Other `TabIcon` animations (same view)

- **Crash animation** (`TabIcon::CrashAnimation`, a `gfx::LinearAnimation` with
  `base::Seconds(1)` and 25 fps,
  [tab_icon.cc:65-89](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L65-L89)):
  for the first half (`state < 0.5`) `hiding_fraction_ = state * 2.0` slides
  the normal icon down; for the second half
  `should_display_crashed_favicon_ = true` and
  `hiding_fraction_ = 1.0 - (state - 0.5) * 2.0` slides the sad-tab favicon in.
  Started in `SetCrashed()` only when transitioning from non-crashed after
  initial data
  ([tab_icon.cc:517-546](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L517-L546)).
  The sad icon is `IDR_CRASH_SAD_FAVICON` themed by `tabs::ThemeFaviconForTab()`
  ([tab_icon.cc:355-369](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L355-L369)).
- **Discard ring**: `favicon_size_animation_` duration 250 ms rich;
  `tab_discard_animation_` (`gfx::LinearAnimation` duration
  `RichAnimationDuration(1 s)`) fades the dotted ring; ring color
  `kColorTabDiscardRingFrameActive` / `kColorTabDiscardRingFrameInactive`
  ([tab_icon.cc:314-338](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L314-L338),
  [tab_icon.cc:467-499](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L467-L499)).
  Those colors are
  `BlendForMinContrastWithSelf(kColorTabBackgroundInactiveFrameActive/Inactive, 3.0)`
  ([tab_strip_color_mixer.cc:174-179](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/tab_strip_color_mixer.cc#L174-L179)).
- **Attention indicator**: a filled circle of radius
  `kAttentionIndicatorRadius = 3` DIP with a clear cutout of radius `4.5` DIP
  at the bottom-right of the favicon (bottom-left in RTL), color
  `GetCascadingAccentColor()`
  ([tab_icon.cc:280-312](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L280-L312)).

### 4.5 Layer optimization

`TabIcon::UpdateThrobber()` paints the icon to its own layer when
`can_paint_to_layer_` is true and any of the loading animation, favicon size
animation or discard animation is active; the layer is created with
`SetFillsBoundsOpaquely(false)`. It avoids layer allocation while the contents
bounds are still empty
([tab_icon.cc:552-584](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L552-L584)).
`SetData()` calls `UpdateThrobber()` after updating the network state
([tab_icon.cc:121-145](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/tabs/tab/tab_icon.cc#L121-L145)).

## 5. Reload / stop button

The native `ReloadButton` is used by default (see the feature table above).
It derives from `ToolbarButton`, which derives from `views::LabelButton`
([reload_button.h:37](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.h#L37),
[toolbar_button.cc:102-114](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_button.cc#L102-L114)).

### 5.1 Geometry, icons and icon colors

- Target size: icon size `kToolbarButtonIconSize`
  = `kDefaultIconSizeChromeRefresh = 20` DIP (non-touch; 24 in touch UI)
  ([layout_constants.cc:137-139](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L137-L139),
  [layout_constants.h:376-378](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.h#L376-L378),
  [layout_constants.cc:229-230](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L229-L230)).
  With `TOOLBAR_BUTTON` insets of 7 DIP per side, the target size is
  34 × 34 DIP; `kToolbarButtonHeight` and `kLocationBarHeight` are both 34 in
  non-touch UI
  ([layout_constants.cc:135-136](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L135-L136),
  [layout_constants.cc:90-91](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L90-L91),
  [layout_constants.cc:228-230](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/layout_constants.cc#L228-L230)).
- Default icons (`IsRoundedIconsEnabled() == false`):
  - reload: `vector_icons::kReloadChromeRefreshOldIcon`
  - reload touch: `kReloadTouchOldIcon`
  - stop: `kNavigateStopChromeRefreshOldIcon`
  - stop touch: `kNavigateStopTouchOldIcon`
  ([reload_button.cc:68-79](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L68-L79)).
- Preferred `Button`/`LabelButton` icon color states come from
  `ToolbarButton::GetForegroundColor()`
  ([toolbar_button.cc:245-262](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_button.cc#L245-L262)):
  - normal: `kColorToolbarButtonIcon`
  - hovered: `kColorToolbarButtonIconHovered`
  - pressed: `kColorToolbarButtonIconPressed`
  - disabled: `kColorToolbarButtonIconInactive`
  - plus, if `has_in_product_help_promo_`:
    `kColorToolbarFeaturePromoHighlight`
- Under the default material overrides
  ([material_chrome_color_mixer.cc:545-561](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/material_chrome_color_mixer.cc#L545-L561)):
  - `kColorToolbarButtonIcon` = `kColorSysOnSurfaceSecondary` =
    `kColorRefNeutral30` light `#42444D`, `kColorRefNeutral80` dark `#C2C3CC`
    ([sys_color_mixer.cc:219-220](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/sys_color_mixer.cc#L219-L220),
    [ref_color_mixer.cc:107](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/ref_color_mixer.cc#L107),
    [ref_color_mixer.cc:112](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/ref_color_mixer.cc#L112)).
  - `kColorToolbarButtonIconHovered = kColorToolbarButtonIcon` and
    `kColorToolbarButtonIconPressed = kColorToolbarButtonIconHovered`, so the
    glyph itself does **not** change color on hover or press
    ([material_chrome_color_mixer.cc:552-555](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/material_chrome_color_mixer.cc#L552-L555)).
  - `kColorToolbarButtonIconInactive = GetResultingPaintColor(kColorSysStateDisabled, kColorToolbar)`
    ([material_chrome_color_mixer.cc:553-555](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/material_chrome_color_mixer.cc#L553-L555));
    `kColorSysStateDisabled` is `SetAlpha(kColorRefNeutral10, 0x60)` light or
    `SetAlpha(kColorRefNeutral90, 0x60)` dark
    ([sys_color_mixer.cc:298-300](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/sys_color_mixer.cc#L298-L300)).
    This is the state shown while the stop→reload switch is being delayed over
    the button.

The non-material definitions used when custom themes or high contrast disable
material overrides are in
[chrome_color_mixer.cc:846-854](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/chrome_color_mixer.cc#L846-L854):
`kColorToolbarButtonIconDefault = HSLShift(kGoogleGrey700, TINT_BUTTONS)`
(`kGoogleGrey700 = #5F6368`,
[color_palette.h:69](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/color_palette.h#L69)),
`kColorToolbarButtonIconInactive = SetAlpha(kColorToolbarButtonIcon, gfx::kGoogleGreyAlpha500)`
(`0x6E`,
[color_palette.h:149](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/color_palette.h#L149)).

### 5.2 State variables and the exact `ChangeMode()` rules

`ReloadButton` has
([reload_button.h:126-133](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.h#L126-L133)):

- `intended_mode_` — mode desired if no timer is running (initially `kReload`)
- `visible_mode_` — mode currently shown (initially `kReload`)
- `animate_transitions_` — false initially; set true by `ButtonPressed()`

`ReloadControl::Mode` is `{ kReload = 0, kStop }`
([reload_control.h:17-21](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_control.h#L17-L21)).

`ChangeMode(Mode mode, bool force)`
([reload_button.cc:102-131](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L102-L131)):

```cpp
intended_mode_ = mode;

if (force || (!IsMouseHovered() && !testing_mouse_hovered_) ||
    ((mode == Mode::kStop) ? !double_click_timer_.IsRunning()
                           : (visible_mode_ != Mode::kStop))) {
  double_click_timer_.Stop();
  mode_switch_timer_.Stop();
  SetVisibleMode(mode);
  SetEnabled(true);
} else if (visible_mode_ != Mode::kReload) {
  SetEnabled(false);

  // Go ahead and change to reload after a bit, which allows repeated
  // reloads without moving the mouse.
  if (!mode_switch_timer_.IsRunning()) {
    mode_switch_timer_.Start(FROM_HERE, mode_switch_timer_delay_, this,
                             &ReloadButton::OnStopToReloadTimer);
  }
}
```

Consequently:

- A change to `kStop` is applied immediately when the button is not hovered,
  or when the double-click timer has expired; hovering alone does **not** delay
  reload→stop.
- A change to `kReload` while `visible_mode_ == kStop` and the mouse is hovered
  is deferred: the button is disabled and a one-shot timer starts (or continues)
  for `mode_switch_timer_delay_`.
- If `visible_mode_` is already `kReload`, `ChangeMode(kReload, false)` is
  immediate even while hovered (third condition true).

### 5.3 Timers

| Timer | Delay | Meaning | Source |
| --- | --- | --- | --- |
| `double_click_timer_` | `views::GetDoubleClickInterval()` — on Windows `base::Milliseconds(::GetDoubleClickTime())`; Windows default 500 ms, user-configurable | after a reload click, suppresses reload→stop so a double click performs two reloads instead of stopping | [constructor](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L80-L81), [Windows getter](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/metrics_aura.cc#L14-L22) |
| `mode_switch_timer_` | `base::Milliseconds(1350)` | delay before a hovered stop button switches back to reload; also disables the button while waiting | [constructor](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L80-L81), [ChangeMode](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L121-L130) |

Test overrides exist for both delays:
`set_double_click_timer_delay_for_testing()` and
`set_mode_switch_timer_delay_for_testing()`
([reload_button.h:79-87](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.h#L79-L87)).

### 5.4 Hover behavior in detail

1. **Loading finishes while the pointer is over the stop button**:
   `ChangeMode(kReload, false)` sees hovered + `visible_mode_ == kStop` +
   `mode != kStop`, so it calls `SetEnabled(false)` and starts
   `mode_switch_timer_` for 1350 ms. The disabled icon uses
   `kColorToolbarButtonIconInactive` (and `ToolbarButton::StateChanged()`
   turns the ink drop `OFF` in the disabled state,
   [toolbar_button.cc:408-420](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_button.cc#L408-L420)).
   This is the "prevent mis-clicks" behavior documented on the class
   ([reload_button.h:29-34](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.h#L29-L34)).
2. **Pointer leaves during that wait**: `ReloadButton::OnMouseExited()` calls
   `ToolbarButton::OnMouseExited()` and, unless the reload menu is showing,
   `ChangeMode(intended_mode_, true)` immediately, canceling the timer
   ([reload_button.cc:143-148](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L143-L148)).
3. **Pointer stays 1350 ms**: `OnStopToReloadTimer()` calls
   `ChangeMode(intended_mode_, true)`, which switches to reload even though the
   pointer is still hovering
   ([reload_button.cc:373-376](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L373-L376)).
4. **User clicks the stop button while hovering**: handled directly in
   `ButtonPressed()`; it calls `ChangeMode(kReload, true)` with `force = true`,
   so the button becomes reload immediately despite hover
   ([reload_button.cc:317-327](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L317-L327)).
5. **User clicks reload, then loading starts within the double-click interval**:
   `double_click_timer_` is running, so `ChangeMode(kStop, false)` is not applied
   immediately. The timer callback `OnDoubleClickTimer()` calls
   `ChangeMode(intended_mode_, false)` when it fires, applying the pending stop
   ([reload_button.cc:347-348](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L347-L348),
   [reload_button.cc:367-371](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L367-L371)).
   `ChangeMode(kStop, false)` calls `double_click_timer_.Stop()` only when it
   actually applies the mode
   ([reload_button.cc:111-114](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L111-L114)).

These cases are covered by `ReloadButtonTest.DoubleClickTimer`,
`DisableOnHover`, `ResetOnClick` and `ResetOnTimer` in
[reload_button_unittest.cc:138-218](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button_unittest.cc#L138-L218).

### 5.5 Click behavior

`ReloadButton::ButtonPressed()` ([reload_button.cc:301-357](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L301-L357)):

- Calls `ExternalProtocolHandler::PermitLaunchUrl()` and `ClearPendingMenu()`.
- If `visible_mode_ == Mode::kStop`: executes `IDC_STOP` with
  `WindowOpenDisposition::kCurrentTab`, sets `animate_transitions_ = true`,
  calls `ChangeMode(Mode::kReload, true)`, and returns.
- Otherwise (reload mode), if `double_click_timer_` is not running:
  - Shift or Ctrl held → `IDC_RELOAD_BYPASSING_CACHE` (and strips those flags
    before computing the disposition); otherwise `IDC_RELOAD`.
  - Starts `double_click_timer_` for `double_click_timer_delay_`.
  - Sets `animate_transitions_ = true`.
  - Executes the browser command with disposition from event flags; records
    metrics and increments `testing_reload_count_`.
- If the double-click timer is running, a second click does nothing
  (reload count unchanged); verified by
  [ReloadButtonTest.DoubleClickTimer](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button_unittest.cc#L138-164).

The triggerable event flags are left or middle mouse button
([reload_button.cc:87-88](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L87-L88)).

`BrowserView::UpdateReloadStopState(is_loading, force)` is the entry point that
maps loading state to the button:
`mode = is_loading ? kStop : kReload`, then
`reload_button->ChangeMode(mode, force)`
([browser_view.cc:2446-2454](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/frame/browser_view.cc#L2446-L2454)).

Tooltip and accessible text
([reload_button.cc:89](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L89),
[reload_button.cc:158-167](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L158-L167),
[generated_resources.grd:9692-9700](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/app/generated_resources.grd#L9692-L9700)):

| State | Tooltip |
| --- | --- |
| reload, no DevTools menu | `Reload this page` (`IDS_TOOLTIP_RELOAD`) |
| reload, DevTools connected (`ShouldShowMenu()`) | `Reload this page, hold to see more options` (`IDS_TOOLTIP_RELOAD_WITH_MENU`) |
| stop | `Stop loading this page` (`IDS_TOOLTIP_STOP`) |

The accessible name is set to `IDS_ACCNAME_RELOAD` (`Reload`), and
`UpdateAccessibleHasPopup()` sets `HasPopup::kMenu` only when DevTools is
connected and the visible mode is reload
([reload_button.cc:89-90](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L89-L90),
[reload_button.cc:378-384](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L378-L384),
[generated_resources.grd:10414-10416](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/app/generated_resources.grd#L10414-L10416)).

The DevTools drop-down menu has three items: `Normal Reload`,
`Hard Reload`, `Empty Cache and Hard Reload`
([reload_button.cc:184-193](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L184-L193),
[generated_resources.grd:4617-4624](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/app/generated_resources.grd#L4617-L4624)).

## 6. Reload button hover visuals and animation

### 6.1 Ink drop configuration

`ToolbarButton` calls `ConfigureInkDrop()` with a
`ToolbarButtonHighlightPathGenerator`
([toolbar_button.cc:116-117](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_button.cc#L116-L117)).
`ConfigureInkDrop()` sets
([toolbar_ink_drop_util.cc:80-99](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_ink_drop_util.cc#L80-L99)):

- `SetHasInkDropActionOnClick(true)`,
- highlight path generator installed,
- `InkDropMode::ON`,
- `SetVisibleOpacity(kToolbarInkDropVisibleOpacity)` with
  `kToolbarInkDropVisibleOpacity = 0.06f`
  ([toolbar_ink_drop_util.h:19](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_ink_drop_util.h#L19)),
- `SetHighlightOpacity(kToolbarInkDropHighlightVisibleAlpha / 255.0f)` with
  `kToolbarInkDropHighlightVisibleAlpha = 0x14` (20, ≈ 0.07843)
  ([chrome_color_provider_utils.h:16](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/chrome_color_provider_utils.h#L16)),
- base color callback `GetToolbarInkDropBaseColor()` →
  `kColorToolbarInkDrop`
  (non-material `GetColorWithMaxContrast(kColorToolbar)`,
  [chrome_color_mixer.cc:862](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/chrome_color_mixer.cc#L862)),
- hover and ripple callbacks via `CreateToolbarInkdropCallbacks()` with
  `kColorToolbarInkDropHover` and `kColorToolbarInkDropRipple`
  ([toolbar_ink_drop_util.cc:109-150](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_ink_drop_util.cc#L109-L150)).

The hover highlight is created as an `InkDropHighlight` whose color is the RGB of
`kColorToolbarInkDropHover` made opaque, with
`visible_opacity = SkColorGetA(hover_color) / 255.0f`
([toolbar_ink_drop_util.cc:129-150](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_ink_drop_util.cc#L129-L150)).
Under the default material overrides:

- `kColorToolbarInkDropHover = kColorSysStateHoverOnSubtle`
  ([material_chrome_color_mixer.cc:560](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/material_chrome_color_mixer.cc#L560)).
- `kColorSysStateHoverOnSubtle`: dark `SetAlpha(kColorRefNeutral99, 0x1A)`,
  light `SetAlpha(kColorRefNeutral10, 0x0F)`
  ([sys_color_mixer.cc:275-277](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/sys_color_mixer.cc#L275-L277)).
  So light hover opacity is `0x0F/255 ≈ 0.0588`, dark is
  `0x1A/255 ≈ 0.1020`.
- `kColorToolbarInkDropRipple = kColorSysStateRippleNeutralOnSubtle`
  ([material_chrome_color_mixer.cc:561](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/color/material_chrome_color_mixer.cc#L561)):
  light `SetAlpha(kColorRefNeutral10, 0x14)`, dark
  `SetAlpha(kColorRefNeutral99, 0x29)`
  ([sys_color_mixer.cc:281-283](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/color/sys_color_mixer.cc#L281-L283)).

If an in-product-help promo is attached to the button, the hover color is
replaced by `ui::kColorButtonFeatureAttentionHighlight`
([toolbar_ink_drop_util.cc:136-140](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/toolbar_ink_drop_util.cc#L136-L140)).

### 6.2 Hover fade timing and easing

`InkDropImpl` defines hover fade durations
([ink_drop_impl.cc:23-26](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/ink_drop_impl.cc#L23-L26)):

| Transition | Duration |
| --- | --- |
| Highlight fade in on hover change | 250 ms |
| Highlight fade out on hover change | 250 ms |
| Highlight fade in on focus change | 0 ms |
| Highlight fade out on focus change | 0 ms |
| Highlight fade in on ripple hiding | 250 ms |
| Highlight fade out on ripple showing | 120 ms |
| Highlight fade in on ripple showing | 250 ms |
| Highlight fade out on ripple hiding | 120 ms |
| Hover fade-in after ripple | 1000 ms delay |

On hover, `InkDropImpl::SetHighlight(true, 250 ms)` creates the highlight and
calls `FadeIn(250 ms)`; leaving calls `SetHighlight(false, 250 ms)` →
`FadeOut(250 ms)`
([ink_drop_impl.cc:824-835](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/ink_drop_impl.cc#L824-L835)).
`InkDropHighlight::AnimateFade()` then
([ink_drop_highlight.cc:113-143](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/animation/ink_drop_highlight.cc#L113-L143)):

- computes `effective_duration = gfx::Animation::RichAnimationDuration(duration)`,
- animates the layer opacity from `kHiddenOpacity = 0.0f` to `visible_opacity_`
  for fade-in (or back to 0 for fade-out),
- uses `gfx::Tween::EASE_IN_OUT`.

`Tween::EASE_IN_OUT` in this revision is a piecewise quadratic
([tween.cc:42-45](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#L42-L45)):

```text
EASE_IN_OUT(x) = x < 0.5 ? (2x)^2 / 2 : 1 - ((x - 1) * 2)^2 / 2
```

So the reload button hover highlight is a **250 ms fade to ~5.9% opacity in
light mode (10.2% in dark) with a piecewise-quadratic ease-in-out**, skipped or
shortened to zero only when `RichAnimationDuration` returns zero (Windows
animations disabled / remote session).

### 6.3 What the 300 ms / Lottie path does when enabled

This path is **disabled by default** (`kToolbarGlowUp` off), but the exact
values in the source are:

- Constants: `kReloadStopAnimationBoundary = {0.0f, 123.0f / 400.0f}`,
  `kStopReloadAnimationBoundary = {200.0f / 400.0f, 300.0f / 400.0f}`,
  `kIconAnimationTime = base::Milliseconds(300)`,
  `kIconAnimationTween = gfx::Tween::Type::FAST_OUT_SLOW_IN_3`
  ([reload_button.cc:45-53](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L45-L53)).
- The Lottie asset is `IDR_RELOAD_LOTTIE` =
  `resources/toolbar/reload.json`
  ([browser_resources.grd:73](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/browser_resources.grd#L73)).
  The JSON header is `{"v":"5.12.1","fr":60,"ip":0,"op":400,"w":240,"h":240,"nm":"[Prog] refresh",...}`
  ([reload.json:1](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/resources/toolbar/reload.json#L1)):
  400 frames at 60 fps, 240 × 240, native duration
  `400 / 60 = 6.6667 s`.
- `SetVisibleMode()` plays the animation only when
  `features::IsToolbarGlowUpReloadEnabled() && !touch_ui && animate_transitions_`
  ([reload_button.cc:195-198](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L195-L198)).
  `animate_transitions_` starts false and is set true only in `ButtonPressed()`
  ([reload_button.cc:324,349](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L324));
  entering reload mode sets it back to false
  ([reload_button.cc:270](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L270)).
  Verified by
  [ReloadButtonTest.AnimateTransitionsOnButtonPress](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button_unittest.cc#L439-471).
- reload→stop config: boundary `[0, 123/400]`, tween `FAST_OUT_SLOW_IN_3`,
  duration 300 ms
  ([reload_button.cc:273-286](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L273-L286)).
- stop→reload config: boundary `[200/400, 300/400]`, tween
  `FAST_OUT_SLOW_IN_3`, duration 300 ms
  ([reload_button.cc:244-260](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L244-L260)).
- If reload→stop is interrupted and reload is requested while progress is
  between 0 and 123/400, it plays the remainder of `[progress, 123/400]` then
  `[200/400, 300/400]`, scaling both durations by
  `time_scale = lerp(progress / (123/400), 0.66f, 1.0f)`
  ([reload_button.cc:203-241](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/chrome/browser/ui/views/toolbar/reload_button.cc#L203-L241)).
- `FAST_OUT_SLOW_IN_3` is `gfx::CubicBezier(0.2, 0, 0, 1)`
  ([tween.cc:92-95](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/gfx/animation/tween.cc#L92-L95)).
- `SingleAnimatedImageContainer::PlayNextAnimationCycle()` sets the slide
  tween to the config tween and the duration to the config duration (300 ms)
  when non-zero, resets to 0 and calls `Show()`
  ([single_animated_image_container.cc:147-176](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/controls/button/single_animated_image_container.cc#L147-L176)).
  Progress maps `slide_animation_.GetCurrentValue()` linearly into
  `[start_offset, end_offset]`
  ([single_animated_image_container.cc:107-117](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/controls/button/single_animated_image_container.cc#L107-L117));
  playback is skipped entirely when `!gfx::Animation::ShouldRenderRichAnimation()`
  ([single_animated_image_container.cc:131-136](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/controls/button/single_animated_image_container.cc#L131-L136)).
  The Lottie frames are tinted to `GetForegroundColor(GetState())` with a
  `SkBlendMode::kSrcIn` blend color filter
  ([single_animated_image_container.cc:35-49](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/controls/button/single_animated_image_container.cc#L35-L49)),
  and the animation resets to the static vector icon when it ends
  (`AnimationEndBehavior::kReset`,
  [single_animated_image_container.cc:206-224](https://github.com/chromium/chromium/blob/d5259508ce2741a8a95a777bc5322901f84ffbf2/ui/views/controls/button/single_animated_image_container.cc#L206-L224)).

## 7. Implementation checklist

- [ ] Tab throbber view: 22 × 22 DIP (`16` favicon + `3` border each side),
      drawn in the 16 × 16 contents rect.
- [ ] Throbber pen: 2 DIP stroke, round caps, anti-aliased, arc circle 14 DIP
      (1 DIP inset) centered in the 16 × 16 favicon box.
- [ ] Throbber color: cascading accent computed as
      `BlendForMinContrast(kColorFocusableBorderFocused, kColorToolbar, nullopt, 3.0)`;
      default light `#0B57D0`, dark `#A8C7FA`.
- [ ] Throbber timing: 270° max sweep, 2/3 s arc keyframe with
      `cubic-bezier(0.4, 0, 0.2, 1)` sweep easing (sweep keyframe offset 1,
      i.e. starts at 5° and grows), 1568 ms per full start-angle rotation,
      5° minimum sweep, 270° rotation keyframe step every two sweep frames.
- [ ] Stepper: 30 ms timer in `BrowserView` while visible and any tab has
      `ShouldShowLoadingUI()`; per-tab elapsed starts at first throbber paint.
- [ ] `kWaiting`: spinner only, favicon hidden entirely. `kLoading`: spinner +
      non-default favicon clipped to a 10 DIP circle at 10/16 scale, drawn
      underneath. Default favicon is hidden while loading.
- [ ] `kNone` / `kError`: no spinner, full 16 DIP favicon.
- [ ] Loading title: `Loading...` while `should_render_loading_title` and the
      throbber is showing.
- [ ] Favicon grow after load: 250 ms rich animation, `diameter(t) = 10 + (16√2 − 10) · (1 − (1 − t)²)²`,
      scale `min(diameter, 16) / 16`; full scale at ~110.7 ms; clip circle
      continues to 16√2 ≈ 22.627 DIP.
- [ ] Session-restore background tabs hide the throbber until activated.
- [ ] Reload button: 34 × 34 DIP target, 20 DIP icon, icon 20 normal/hover/
      pressed, 0x60-alpha disabled; hover highlight 0x0F alpha light /
      0x1A dark, 250 ms piecewise-quadratic ease-in-out; no glyph color change
      on hover.
- [ ] Reload→stop applies immediately unless the double-click timer
      (Windows `GetDoubleClickTime()`, default 500 ms) is running.
- [ ] Stop→reload when hovered: disable button and wait 1350 ms; pointer exit
      switches immediately; clicking stop switches immediately; the disabled
      hover delay is the only hover-caused delay.
- [ ] Reload click issues `IDC_RELOAD` (Shift/Ctrl: `IDC_RELOAD_BYPASSING_CACHE`);
      stop click issues `IDC_STOP`; tooltip changes between
      `Reload this page`, `Reload this page, hold to see more options` (DevTools),
      and `Stop loading this page`.
