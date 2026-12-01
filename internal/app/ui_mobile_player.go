package app

import (
	"strconv"
	"time"

	"github.com/egoist/mygo/ui"

	"mygo-music/internal/lyrics"
	"mygo-music/internal/music"
	"mygo-music/internal/player"
)

func (a *app) androidMiniPlayer(c *ui.Context, bind func(ui.Element, string) ui.Element, open func()) {
	pl := a.pl
	tr := pl.Current()
	if tr == nil {
		return
	}
	p := a.pal
	a.tickTimes(c)
	ui.Column(c.Key("mini-player")).Shrink(0).Margin(0, 12, 4).Padding(5, 8, 6).
		Gap(4).Radius(14).Background(p.sidebar).Children(func() {
		ui.Row(c).AlignItems(ui.Center).Gap(6).Children(func() {
			info := ui.ButtonBase(c.Key("info")).Grow(1).MinWidth(0).MinHeight(48).Radius(8).
				PaddingX(3).Gap(9).AlignItems(ui.Center).Label(T("Open Now Playing"))
			bind(info, "player:expand").OnClick(open)
			info.Children(func() {
				a.cover(c, tr.Album.ImageURL, 112, 42, 7).Shrink(0)
				a.androidPlayerInfo(c, tr, 15)
			})
			a.androidTransport(c, bind, false)
		})
		if duration := pl.Duration(); duration > 0 {
			fraction := float64(pl.Position()) / float64(duration)
			ui.Progress(c, min(1, max(0, fraction))).Height(3).Label(T("Progress"))
		}
	})
}

type androidPlayingState struct {
	queue      bool
	lyricTrack string
	lyricAt    int
}

func (a *app) androidNowPlaying(c *ui.Context, bind func(ui.Element, string) ui.Element, back func()) {
	pl := a.pl
	tr := pl.Current()
	p := a.pal
	w, h := c.Size()
	wide := w >= 720
	padding := float32(12)
	if wide {
		padding = 24
	}
	root := ui.Column(c.Key("expanded-player")).Grow(1).MinHeight(0).Padding(12, padding).Gap(10)
	state := ui.Local(root, "state", func() androidPlayingState {
		return androidPlayingState{lyricAt: -2}
	})
	controls := func() {
		cover := max(96, min(288, w-64, h*0.34))
		if wide {
			cover = max(76, min(288, w*0.29, h*0.47, h-260))
		}
		id := tr.Source + "\x00" + tr.ID
		ui.Column(c.Key("controls")).Gap(12).Children(func() {
			a.cover(c, tr.Album.ImageURL, 640, cover, 16).AlignSelf(ui.Center)
			a.androidPlayerInfo(c, tr, 24)
			if duration := pl.Duration(); duration > 0 {
				ui.Column(c.Key("time")).Gap(2).Children(func() {
					a.androidSeek(c.Key(id), bind, duration)
					ui.Row(c).Justify(ui.SpaceBetween).Children(func() {
						androidText(c, clock(pl.Position()), p.muted, 13).FontFeatures("tnum")
						androidText(c, clock(duration), p.muted, 13).FontFeatures("tnum")
					})
				})
			}
			ui.Row(c.Key("transport")).Justify(ui.Center).AlignItems(ui.Center).Gap(4).Children(func() {
				a.androidTransport(c, bind, true)
			})
		})
	}
	details := func() {
		ui.Row(c.Key("tabs")).Gap(8).Children(func() {
			for _, tab := range []struct {
				label string
				id    string
				queue bool
			}{{T("Lyrics"), "player:lyrics", false}, {T("Up Next"), "player:queue", true}} {
				bg, fg := p.sidebar, p.text
				selected := state.queue == tab.queue
				if selected {
					bg, fg = p.accent, p.onAccent
				}
				button := pillButton(c.Key(tab.id), nil, tab.label, bg, fg).
					Height(44).Grow(1).MinWidth(0).Justify(ui.Center).Label(tab.label).AccessSelected(selected)
				bind(button, tab.id).OnClick(func() { state.queue = tab.queue })
			}
		})
		if state.queue {
			state.lyricAt = -2
			a.androidPlayerQueue(c, bind)
		} else {
			a.androidPlayerLyrics(c, bind, state, tr, wide)
		}
	}
	root.Children(func() {
		ui.Row(c.Key("header")).Gap(12).AlignItems(ui.Center).Children(func() {
			button := pillButton(c.Key("back"), nil, T("Back"), p.sidebar, p.text).Height(44).Label(T("Back"))
			bind(button, "player:back").OnClick(back)
			androidText(c, T("Now Playing"), p.text, 21).FontWeight(700)
		})
		if tr == nil {
			ui.Text(c, T("Not Playing")).TextColor(p.muted)
			return
		}
		a.tickTimes(c)
		if wide {
			ui.Row(c.Key("wide")).Grow(1).MinHeight(0).Gap(26).AlignItems(ui.Stretch).Children(func() {
				ui.Scroll(c.Key("controls-scroll")).Width(min(360, w*0.44)).Padding(4).
					Children(controls)
				ui.Scroll(c.Key("details-scroll")).Grow(1).MinWidth(0).Padding(4).Gap(8).
					Children(details)
			})
		} else {
			ui.Scroll(c.Key("compact")).Grow(1).Padding(4).Gap(12).Children(func() {
				controls()
				details()
			})
		}
	})
}

type androidSeekState struct {
	width float32
	value float64
	held  bool
}

// Keep vertical arrows available for remote focus navigation. Horizontal
// arrows seek, and pointer drags preview a position until release.
func (a *app) androidSeek(c *ui.Context, bind func(ui.Element, string) ui.Element, duration time.Duration) {
	pl, p := a.pl, a.pal
	at, end := pl.Position().Seconds(), duration.Seconds()
	bar := ui.Box(c).Height(44).Radius(7).Focusable().Role(ui.RoleSlider).
		Label(T("Progress")).Range(0, end, at).Step(5).Cursor(ui.CursorPointer)
	// Like SliderBase, take horizontal finger drags before the scroller.
	bar.PointerPosition()
	state := ui.Local(bar, "seek", func() androidSeekState { return androidSeekState{} })
	seek := func(value float64) { pl.Seek(secs(max(0, min(value, end-1)))) }
	bind(bar, "player:seek").
		OnShortcut(0, ui.KeyLeft, func() { seek(pl.Position().Seconds() - 5) }).
		OnShortcut(0, ui.KeyRight, func() { seek(pl.Position().Seconds() + 5) })
	bar.HandleInput(func(ev ui.InputEvent) bool {
		if state.width <= 0 {
			return false
		}
		value := end * float64(min(1, max(0, ev.X/state.width)))
		switch {
		case ev.Kind == ui.InputPointerDown && ev.Button == 0:
			state.held, state.value = true, value
		case ev.Kind == ui.InputPointerMove && state.held:
			state.value = value
		case ev.Kind == ui.InputPointerUp && state.held:
			state.held = false
			if !ev.Canceled {
				seek(value)
			}
		default:
			return false
		}
		return true
	})
	bar.Draw(func(draw *ui.Painter, r ui.Rect) {
		state.width = r.W
		value := pl.Position().Seconds()
		if state.held {
			value = state.value
		}
		fraction := float32(min(1, max(0, value/end)))
		line := ui.Rect{X: r.X, Y: r.Y + r.H/2 - 2, W: r.W, H: 4}
		draw.Fill(line, p.press, 2)
		if fraction > 0 {
			line.W *= fraction
			draw.Fill(line, p.accent, 2)
		}
	})
}

func (a *app) androidPlayerInfo(c *ui.Context, tr *music.Track, size float32) {
	p := a.pal
	ui.Column(c).Grow(1).MinWidth(0).Gap(3).Children(func() {
		androidText(c, tr.Name, p.text, size).FontWeight(700)
		sub, color := tr.ArtistNames(), p.muted
		switch {
		case a.pl.Err() != "":
			sub, color = a.pl.Err(), p.accent
		case a.pl.Loading():
			sub = T("Buffering…")
		}
		if sub != "" {
			androidText(c, sub, color, 13)
		}
	})
}

func (a *app) androidTransport(c *ui.Context, bind func(ui.Element, string) ui.Element, expanded bool) {
	p := a.pal
	pl := a.pl
	button := func(key string, icon *ui.SVG, color ui.Color, size float32, label string, action func()) {
		el := iconButton(c.Key(key), icon, size, color, label).Size(44, 44).Shrink(0)
		bind(el, "player:"+key).OnClick(action)
	}
	if expanded {
		color := p.muted
		if pl.Shuffle() {
			color = p.accent
		}
		button("shuffle", iconShuffle, color, 18, T("Shuffle"), pl.ToggleShuffle)
	}
	button("previous", iconPrev, p.text, 20, T("Previous"), pl.Prev)
	play := playButton(c.Key("play"), pl.Playing(), 24, p.accent).Size(44, 44).Shrink(0)
	bind(play, "player:play").OnClick(pl.TogglePlay)
	button("next", iconNext, p.text, 20, T("Next"), pl.Next)
	if expanded {
		icon, color := iconRepeat, p.muted
		if pl.Repeat() != player.RepeatOff {
			color = p.accent
		}
		if pl.Repeat() == player.RepeatOne {
			icon = iconRepeat1
		}
		button("repeat", icon, color, 18, T("Repeat"), pl.CycleRepeat)
	}
}

func (a *app) androidPlayerLyrics(c *ui.Context, bind func(ui.Element, string) ui.Element, state *androidPlayingState, tr *music.Track, follow bool) {
	pl := a.pl
	p := a.pal
	lines, loaded := pl.Lyrics()
	if len(lines) == 0 {
		label := T("Loading…")
		if loaded {
			label = T("No lyrics. Enjoy the music.")
		}
		ui.Text(c, label).TextColor(p.muted).Padding(8)
		return
	}
	if key := tr.Source + "\x00" + tr.ID; state.lyricTrack != key {
		state.lyricTrack, state.lyricAt = key, -2
	}
	pos := pl.Position()
	at := lyrics.Index(lines, pos)
	if pl.Playing() && at+1 < len(lines) {
		c.After(lines[at+1].At - pos)
	}
	var active ui.Element
	focused := false
	seekable := pl.Duration() > 0
	for i, line := range lines {
		id := "player:line:" + strconv.Itoa(i)
		row := ui.ButtonBase(c.Key(id)).MinHeight(44).Radius(8).Padding(8, 10).
			Column().AlignItems(ui.Start).Gap(4).Label(line.Text).Disabled(!seekable)
		color := p.muted
		if i == at {
			color, active = p.text, row
			row.Background(p.accent.Alpha(0.14).Over(p.bg))
		}
		if seekable {
			bind(row, id).OnClick(func() { pl.Seek(line.At) })
			focused = focused || row.Focused()
		}
		row.Children(func() {
			ui.Text(c, line.Text).FontSize(17).FontWeight(600).TextColor(color)
			if line.Translation != "" {
				ui.Text(c, line.Translation).FontSize(14).TextColor(p.muted)
			}
		})
	}
	if follow && !focused && at != state.lyricAt && active.Valid() {
		active.ScrollIntoView()
	}
	state.lyricAt = at
}

func (a *app) androidPlayerQueue(c *ui.Context, bind func(ui.Element, string) ui.Element) {
	p := a.pal
	pl := a.pl
	order, at := pl.PlayOrder()
	queue := pl.Queue()
	for i, index := range order {
		tr := &queue[index]
		id := "player:queued:" + strconv.Itoa(index)
		row := ui.ButtonBase(c.Key(id)).MinHeight(48).Padding(5, 8).Radius(8).Gap(8).
			AlignItems(ui.Center).Label(tr.Name).Disabled(tr.Unavailable)
		if i == at {
			row.Background(p.accent.Alpha(0.14).Over(p.bg)).AccessSelected(true)
		}
		if !tr.Unavailable {
			bind(row, id).OnClick(func() { pl.Jump(index) })
		}
		row.Children(func() {
			ui.Column(c).Grow(1).MinWidth(0).Gap(2).Children(func() {
				androidText(c, tr.Name, p.text, 15).FontWeight(600)
				if artist := tr.ArtistNames(); artist != "" {
					androidText(c, artist, p.muted, 13)
				}
			})
			if length := tr.Length(); length > 0 {
				androidText(c, clock(length), p.muted, 13)
			}
		})
	}
}
