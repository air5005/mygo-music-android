package app

import (
	"slices"
	"strconv"
	"strings"

	"github.com/egoist/mygo/ui"

	"mygo-music/internal/music"
)

const (
	androidSource = "source"
	androidBack   = "back"
	androidRepo   = "repository"
	androidQuery  = "query"
	androidSearch = "search"
	androidPlay   = "play"
	androidMore   = "more"
)

// The handset and TV use the same screen. The focus order follows the
// controls from top to bottom, including tracks in the scrolling list.
type androidFocus struct {
	wanted         string
	choosingSource bool
}

func (a *app) androidView(c *ui.Context) {
	t := *c.Theme()
	a.pal = paletteFor(&t)
	p := a.pal
	useAccent(&t, p)
	t.Selection = p.accent.Alpha(0.3)
	c.SetTheme(&t)

	w, h := c.Size()
	padding := float32(16)
	if w >= 720 && h >= 400 {
		padding = 28
	}
	root := ui.Column(c.Key("android")).Fill().Background(p.bg).Padding(padding).Gap(12)
	state := ui.Local(root, "view", func() androidFocus {
		return androidFocus{wanted: androidSource}
	})
	var order []string
	bind := func(e ui.Element, id string) ui.Element {
		order = append(order, id)
		e.FocusBind(&state.wanted, id).FocusRing(true).FocusRingColor(p.accent).FocusRingOffset(1)
		if e.Focused() {
			e.Border(2, p.accent)
		}
		return e
	}
	back := func() {
		if state.choosingSource {
			state.choosingSource = false
		} else {
			a.back()
		}
		state.wanted = androidSource
	}
	canBack := state.choosingSource || len(a.history) > 0
	submit := func() {
		query := strings.TrimSpace(a.query)
		if query == "" {
			return
		}
		state.wanted = androidSearch
		a.searchFor(route{page: pageSearch, src: a.id, query: query, kind: music.SearchTracks})
	}

	root.Children(func() {
		ui.Row(c.Key("header")).Gap(8).AlignItems(ui.Center).Children(func() {
			bind(androidButton(c.Key(androidSource), p, a.library.name()), androidSource).Shrink(1).MinWidth(0).
				OnClick(func() {
					if state.choosingSource {
						back()
						return
					}
					state.choosingSource = true
					state.wanted = "source:" + a.id
				})
			if canBack {
				bind(androidButton(c.Key(androidBack), p, T("Back")), androidBack).OnClick(back)
			}
		})

		if state.choosingSource {
			ui.Scroll(c.Key("sources")).Grow(1).Gap(8).Padding(3).Children(func() {
				for _, lib := range a.libs {
					id := "source:" + lib.id
					bind(androidButton(c.Key(id), p, lib.name()), id).OnClick(func() {
						a.switchSource(lib.id)
						state.choosingSource = false
						state.wanted = androidSource
					})
				}
				bind(androidButton(c.Key(androidRepo), p, T("Install from GitHub")), androidRepo).OnClick(a.askForRepo)
			})
			return
		}

		if a.can("search") {
			ui.Row(c.Key("search-bar")).Gap(8).AlignItems(ui.Center).Children(func() {
				field := ui.TextInput(c.Key(androidQuery), &a.query).Label(T("Search")).Placeholder(T("Search")).
					Grow(1).MinWidth(0).MinHeight(48).FontSize(16).Keyboard(ui.KeyboardSearch).ReturnKey(ui.ReturnSearch)
				bind(field, androidQuery).OnSubmit(submit)
				bind(androidButton(c.Key(androidSearch), p, T("Search")), androidSearch).OnClick(submit)
			})
		}

		a.androidPlayer(c, bind)
		r := a.route
		ui.Scroll(c.Key(r)).Grow(1).Gap(8).Padding(3).Children(func() {
			lib := a.library
			switch r.page {
			case pageHome:
				if lib.home != nil {
					a.androidBrowse(c, lib, lib.home, bind, state)
				} else if lib.homeLoading {
					ui.Text(c, T("Loading…")).TextColor(p.muted)
				} else if lib.homeErr != "" {
					ui.Text(c, lib.homeErr).TextColor(p.text)
					bind(androidButton(c.Key(androidMore), p, T("Retry")), androidMore).OnClick(func() {
						state.wanted = androidSource
						a.loadHome(lib)
					})
				} else {
					a.androidTracks(c, "recent:", lib.recent, bind)
				}
				return
			case pageBrowse:
				if data := lib.browses[r.id]; data != nil {
					switch {
					case data.page != nil:
						a.androidBrowse(c, lib, data.page, bind, state)
					case data.loading:
						ui.Text(c, T("Loading…")).TextColor(p.muted)
					case data.err != "":
						ui.Text(c, data.err).TextColor(p.text)
						bind(androidButton(c.Key(androidMore), p, T("Retry")), androidMore).OnClick(func() {
							state.wanted = androidSource
							a.loadBrowse(lib, r.id, true)
						})
					}
				}
				return
			case pageSearch:
			default:
				return
			}
			data := lib.searches[r]
			if data == nil {
				return
			}
			tracks := data.res.Tracks
			a.androidTracks(c, "track:", tracks, bind)
			switch {
			case data.page.loading:
				ui.Text(c, T("Loading…")).TextColor(p.muted)
			case data.page.err != "":
				ui.Text(c, data.page.err).TextColor(p.text)
				bind(androidButton(c.Key(androidMore), p, T("Retry")), androidMore).OnClick(func() {
					state.wanted = androidSearch
					a.moreResults(lib, r, data)
				})
			case data.page.loaded && len(tracks) == 0:
				ui.Text(c, T("Nothing found")).TextColor(p.muted)
			case data.page.more:
				bind(androidButton(c.Key(androidMore), p, T("More")), androidMore).OnClick(func() {
					if len(tracks) > 0 && !tracks[len(tracks)-1].Unavailable {
						state.wanted = "track:" + strconv.Itoa(len(tracks)-1)
					} else {
						state.wanted = androidSearch
					}
					a.moreResults(lib, r, data)
				})
			}
		})
	})

	move := func(delta int) {
		state.wanted = androidFocusTarget(order, ui.FocusedValue(c, &state.wanted), delta)
	}
	c.OnShortcut(0, ui.KeyUp, func() { move(-1) })
	c.OnShortcut(0, ui.KeyDown, func() { move(1) })
	// A text field handles the horizontal arrows for its caret.
	c.OnShortcut(0, ui.KeyLeft, func() { move(-1) })
	c.OnShortcut(0, ui.KeyRight, func() { move(1) })
	if canBack {
		c.OnShortcut(0, ui.KeyBack, back)
		c.OnShortcut(0, ui.KeyEscape, back)
	}

	a.signInDialog(c, p)
	a.installDialog(c, p)
	if a.toast != "" {
		c.Toast(a.toast)
		a.toast = ""
	}
}

// Render the playable parts of a source's Home and Browse pages. Several
// radio plugins, including RoamDial, represent live streams as tracks here.
func (a *app) androidBrowse(c *ui.Context, lib *library, page *music.Browse, bind func(ui.Element, string) ui.Element, state *androidFocus) {
	p := a.pal
	if page.Title != "" {
		androidText(c, page.Title, p.text, 20).FontWeight(700)
	}
	open := func(page string) {
		state.wanted = androidSource
		a.open(route{page: pageBrowse, src: lib.id, id: page})
	}
	for i, section := range page.Sections {
		if len(section.Tracks)+len(section.Stations)+len(section.Links) == 0 && section.MorePage == "" {
			continue
		}
		key := "section:" + strconv.Itoa(i) + ":"
		if section.Title != "" {
			androidText(c.Key(key+"heading"), section.Title, p.text, 17).FontWeight(600).Margin(6, 0, 0, 0)
		}
		a.androidTracks(c, key+"track:", section.Tracks, bind)
		for j, station := range section.Stations {
			id := key + "station:" + strconv.Itoa(j)
			bind(androidButton(c.Key(id), p, station.Name), id).OnClick(func() { a.playStation(lib, &station) })
		}
		for j, link := range section.Links {
			id := key + "link:" + strconv.Itoa(j)
			bind(androidButton(c.Key(id), p, link.Title), id).OnClick(func() { open(link.Page) })
		}
		if section.MorePage != "" {
			id := key + "more"
			bind(androidButton(c.Key(id), p, T("More")), id).OnClick(func() { open(section.MorePage) })
		}
	}
}

func (a *app) androidTracks(c *ui.Context, prefix string, tracks []music.Track, bind func(ui.Element, string) ui.Element) {
	p := a.pal
	current := a.pl.Current()
	for i, track := range tracks {
		id := prefix + strconv.Itoa(i)
		row := ui.ButtonBase(c.Key(id)).Column().AlignItems(ui.Start).Gap(3).Padding(10, 12).
			MinHeight(52).Radius(8).Background(p.sidebar).Label(track.Name).Disabled(track.Unavailable)
		if row.Hovered() || row.Pressed() {
			row.Background(p.press.Over(p.sidebar))
		}
		if !track.Unavailable {
			bind(row, id).OnClick(func() { a.pl.PlayTrack(tracks, i) })
		}
		if sameTrack(current, &track) {
			row.Background(p.accent.Alpha(0.16).Over(p.sidebar))
		}
		row.Children(func() {
			androidText(c, track.Name, p.text, 16).FontWeight(600)
			if who := track.ArtistNames(); who != "" {
				androidText(c, who, p.muted, 14)
			}
		})
	}
}

func androidFocusTarget(order []string, current string, delta int) string {
	if len(order) == 0 {
		return ""
	}
	at := slices.Index(order, current)
	if at < 0 {
		return order[0]
	}
	return order[min(len(order)-1, max(0, at+delta))]
}

func androidButton(c *ui.Context, p palette, label string) ui.Element {
	b := ui.ButtonBase(c).MinHeight(48).Padding(9, 14).Radius(8).
		AlignItems(ui.Center).Justify(ui.Center).Background(p.sidebar).Label(label)
	if b.Hovered() || b.Pressed() {
		b.Background(p.press.Over(p.sidebar))
	}
	b.Children(func() {
		androidText(c, label, p.text, 16).FontWeight(600)
	})
	return b
}

func androidText(c *ui.Context, label string, color ui.Color, size float32) ui.Element {
	return ui.Text(c, label).SingleLine().Shrink(1).MinWidth(0).FontSize(size).TextColor(color)
}

func (a *app) androidPlayer(c *ui.Context, bind func(ui.Element, string) ui.Element) {
	p := a.pal
	track := a.pl.Current()
	if track == nil {
		return
	}
	ui.Row(c.Key("player")).Gap(10).AlignItems(ui.Center).Children(func() {
		label := T("Play")
		if a.pl.Playing() {
			label = T("Pause")
		}
		bind(androidButton(c.Key(androidPlay), p, label), androidPlay).OnClick(a.pl.TogglePlay)
		ui.Column(c.Key("track")).Grow(1).MinWidth(0).Gap(3).Children(func() {
			androidText(c, track.Name, p.text, 16).FontWeight(600)
			detail := track.ArtistNames()
			if a.pl.Loading() {
				detail = T("Loading…")
			}
			if detail != "" {
				androidText(c, detail, p.muted, 14)
			}
		})
		if a.pl.Ready() && a.pl.Duration() > 0 {
			androidText(c, clock(a.pl.Position())+" / "+clock(a.pl.Duration()), p.muted, 14)
			a.tickTimes(c)
		}
	})
}
