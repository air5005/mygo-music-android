package app

import (
	"slices"
	"strconv"
	"strings"

	"github.com/egoist/mygo/ui"

	"mygo-music/internal/local"
	"mygo-music/internal/music"
)

const (
	androidSource          = "source"
	androidBack            = "back"
	androidRepo            = "repository"
	androidQuery           = "query"
	androidSearch          = "search"
	androidMore            = "more"
	androidTVSourceColumns = 3
)

type androidFocus struct {
	wanted         string
	contentFocus   string
	choosingSource bool
	remote         bool
}

func (a *app) androidView(c *ui.Context) {
	t := *c.Theme()
	a.pal = paletteFor(&t)
	p := a.pal
	useAccent(&t, p)
	t.Selection = p.accent.Alpha(0.3)
	c.SetTheme(&t)

	w, h := c.Size()
	wide := w >= 720 && h >= 400
	root := ui.Column(c.Key("android")).Fill().Background(p.bg)
	state := ui.Local(root, "view", func() androidFocus {
		return androidFocus{wanted: androidSource}
	})
	var mainOrder, railOrder []string
	register := func(e ui.Element, id string, order *[]string) ui.Element {
		*order = append(*order, id)
		e.FocusBind(&state.wanted, id).FocusRing(false)
		if (wide || state.remote) && e.Focused() {
			e.Border(2, p.accent)
		}
		return e
	}
	bind := func(e ui.Element, id string) ui.Element {
		return register(e, id, &mainOrder)
	}
	rail := func(e ui.Element, id string) ui.Element {
		return register(e, id, &railOrder)
	}
	openSources := func() {
		state.choosingSource = true
		state.wanted = "source:" + a.id
	}
	back := func() {
		switch {
		case a.nowPlaying:
			a.nowPlaying = false
			state.wanted = "player:expand"
		case state.choosingSource:
			state.choosingSource = false
			state.wanted = androidSource
		default:
			a.back()
			state.wanted = androidSource
		}
	}
	canBack := a.nowPlaying || state.choosingSource || len(a.history) > 0
	submit := func() {
		query := strings.TrimSpace(a.query)
		if query == "" {
			return
		}
		state.wanted = androidSearch
		a.searchFor(route{page: pageSearch, src: a.id, query: query, kind: music.SearchTracks})
	}
	navigate := func(page pageKind) {
		if page == pageSearch {
			state.wanted = androidQuery
			return
		}
		a.open(route{page: page, src: a.id})
		state.wanted = androidSource
	}

	root.Children(func() {
		if a.nowPlaying && a.pl.Current() != nil {
			a.androidNowPlaying(c, bind, back)
			return
		}
		a.androidHeader(c, bind, canBack, openSources, back)
		if state.choosingSource || a.route.page == pagePlugins {
			a.androidSources(c, bind, state, wide)
		} else if wide {
			ui.Row(c.Key("main-layout")).Grow(1).MinHeight(0).AlignItems(ui.Stretch).Children(func() {
				a.androidRail(c, rail, navigate)
				a.androidMain(c, bind, state, submit, openSources, true)
			})
		} else {
			a.androidMain(c, bind, state, submit, openSources, false)
		}
		a.androidMiniPlayer(c, bind, func() {
			a.nowPlaying = true
			state.wanted = "player:back"
		})
		if !wide && !state.choosingSource {
			ui.Box(c.Key("navigation-divider")).Height(1).Background(p.hairline)
			ui.Row(c.Key("navigation")).Padding(4, 12).Gap(4).Background(p.bg).Children(func() {
				a.androidNavigation(c, bind, navigate, false)
			})
		}
	})

	move := func(delta int, across bool) {
		state.remote = true
		current := ui.FocusedValue(c, &state.wanted)
		if wide && !across && strings.HasPrefix(current, "source:") && (state.choosingSource || a.route.page == pagePlugins) {
			delta *= androidTVSourceColumns
		}
		inRail := slices.Contains(railOrder, current)
		if across && len(railOrder) > 0 {
			if delta < 0 && !inRail {
				state.contentFocus = current
				state.wanted = railOrder[0]
				return
			}
			if delta > 0 && inRail {
				state.wanted = state.contentFocus
				if !slices.Contains(mainOrder, state.wanted) {
					state.wanted = mainOrder[0]
				}
				return
			}
		}
		order := mainOrder
		if inRail {
			order = railOrder
		}
		state.wanted = androidFocusTarget(order, current, delta)
	}
	c.OnShortcut(0, ui.KeyUp, func() { move(-1, false) })
	c.OnShortcut(0, ui.KeyDown, func() { move(1, false) })
	c.OnShortcut(0, ui.KeyLeft, func() { move(-1, true) })
	c.OnShortcut(0, ui.KeyRight, func() { move(1, true) })
	if canBack {
		c.OnShortcut(0, ui.KeyBack, back)
		c.OnShortcut(0, ui.KeyEscape, back)
	}

	a.signInDialog(c, p)
	a.installDialog(c, p, wide || state.remote)
	if a.toast != "" {
		c.Toast(a.toast)
		a.toast = ""
	}
}

func (a *app) androidHeader(c *ui.Context, bind func(ui.Element, string) ui.Element, canBack bool, openSources, back func()) {
	p := a.pal
	ui.Row(c.Key("header")).Padding(8, 18).AlignItems(ui.Center).Gap(10).Children(func() {
		ui.Row(c.Key("brand")).Grow(1).MinWidth(0).Gap(9).AlignItems(ui.Center).Children(func() {
			ui.Box(c).Size(30, 30).Shrink(0).Radius(10).Background(p.accent).
				AlignItems(ui.Center).Justify(ui.Center).Children(func() {
				ui.Icon(c, iconNote).Size(17, 17).TextColor(p.onAccent)
			})
			androidText(c, "MyGo Music", p.text, 19).FontWeight(700)
		})
		source := ui.ButtonBase(c.Key(androidSource)).MinHeight(44).MinWidth(0).Padding(8, 10).
			Radius(12).Gap(8).AlignItems(ui.Center).Background(p.sidebar).Label(a.library.name())
		bind(source, androidSource).OnClick(openSources).Children(func() {
			androidText(c, a.library.name(), p.text, 13).FontWeight(600)
			ui.Icon(c, iconDown).Size(14, 14).Shrink(0).TextColor(p.muted)
		})
		if canBack {
			button := iconButton(c.Key(androidBack), iconBack, 20, p.text, T("Back")).Size(44, 44).Shrink(0)
			bind(button, androidBack).OnClick(back)
		}
	})
}

func (a *app) androidNavigation(c *ui.Context, bind func(ui.Element, string) ui.Element, navigate func(pageKind), wide bool) {
	p := a.pal
	for _, item := range []struct {
		page  pageKind
		icon  *ui.SVG
		label string
	}{
		{pageHome, iconHome, T("Home")},
		{pageSearch, iconSearch, T("Search")},
		{pageMobileLibrary, iconPlaylist, T("Library")},
		{pagePlugins, iconPlug, T("Plugins")},
	} {
		if item.page == pageSearch && !a.can("search") {
			continue
		}
		active := a.route.page == item.page ||
			item.page == pageMobileLibrary && (a.route.page == pagePlaylist || a.route.page == pageLiked || a.route.page == pageSavedAlbums)
		id := "nav:" + strconv.Itoa(int(item.page))
		b := ui.ButtonBase(c.Key(id)).MinHeight(46).Radius(11).Label(item.label).AlignItems(ui.Center)
		if wide {
			b.Padding(4, 12).Gap(10)
		} else {
			b.Column().Grow(1).MinWidth(0).Gap(3).Padding(5, 2).Justify(ui.Center)
		}
		color := p.muted
		if active {
			color = p.accent
			b.Background(p.accent.Alpha(0.10).Over(p.bg))
		} else if b.Hovered() || b.Pressed() {
			b.Background(p.hover.Over(p.sidebar))
		}
		bind(b, id).OnClick(func() { navigate(item.page) }).Children(func() {
			ui.Icon(c, item.icon).Size(19, 19).TextColor(color).Shrink(0)
			androidText(c, item.label, color, 12).FontWeight(600)
		})
	}
}

func (a *app) androidRail(c *ui.Context, bind func(ui.Element, string) ui.Element, navigate func(pageKind)) {
	p := a.pal
	bg := ui.Hex("#edf5f7")
	if p.dark {
		bg = p.sidebar
	}
	ui.Scroll(c.Key("rail")).Width(196).Shrink(0).Padding(12, 10).Gap(5).Background(bg).
		Children(func() {
			a.androidNavigation(c, bind, navigate, true)
			if len(a.mine) == 0 {
				return
			}
			androidText(c, T("My Playlists"), p.muted, 12).Margin(12, 10, 3, 0).FontWeight(600)
			for i, pl := range a.mine {
				id := "rail:playlist:" + strconv.Itoa(i)
				b := ui.ButtonBase(c.Key(id)).MinHeight(44).Gap(9).Padding(5, 10).
					Radius(9).AlignItems(ui.Center).Label(pl.Name)
				if a.route.page == pagePlaylist && a.route.id == pl.ID || b.Hovered() {
					b.Background(p.press.Over(bg))
				}
				bind(b, id).OnClick(func() { a.open(route{page: pagePlaylist, src: a.id, id: pl.ID}) }).
					Children(func() {
						ui.Icon(c, iconPlaylist).Size(15, 15).TextColor(p.muted).Shrink(0)
						androidText(c, pl.Name, p.text, 13).FontWeight(500)
					})
			}
		})
}

func (a *app) androidMain(c *ui.Context, bind func(ui.Element, string) ui.Element, state *androidFocus, submit, openSources func(), wide bool) {
	p := a.pal
	padding := float32(18)
	if wide {
		padding = 26
	}
	ui.Column(c.Key("content")).Grow(1).MinWidth(0).MinHeight(0).Children(func() {
		if a.can("search") {
			ui.Row(c.Key("search-bar")).Padding(12, padding, 8, padding).Gap(9).AlignItems(ui.Center).Children(func() {
				field := ui.TextInput(c.Key(androidQuery), &a.query).Label(T("Search")).Placeholder(T("Search")).
					Grow(1).MinWidth(0).MinHeight(44).FontSize(15).Radius(12).
					Keyboard(ui.KeyboardSearch).ReturnKey(ui.ReturnSearch)
				bind(field, androidQuery).OnSubmit(submit)
				button := ui.ButtonBase(c.Key(androidSearch)).Size(46, 44).Shrink(0).Radius(12).
					Background(p.accent).AlignItems(ui.Center).Justify(ui.Center).Label(T("Search"))
				bind(button, androidSearch).OnClick(submit).Children(func() {
					ui.Icon(c, iconSearch).Size(19, 19).TextColor(p.onAccent)
				})
			})
		}
		r := a.route
		ui.Scroll(c.Key(r)).Grow(1).MinHeight(0).Gap(12).Padding(10, padding, 18, padding).Children(func() {
			a.androidPage(c, bind, state, openSources, r)
		})
	})
}

func (a *app) androidPage(c *ui.Context, bind func(ui.Element, string) ui.Element, state *androidFocus, openSources func(), r route) {
	p, lib := a.pal, a.library
	switch r.page {
	case pageHome:
		switch {
		case lib.home != nil:
			a.androidBrowse(c, lib, lib.home, bind, state)
		case lib.homeLoading:
			androidText(c, T("Loading…"), p.muted, 15)
		case lib.homeErr != "":
			ui.Text(c, lib.homeErr).TextColor(p.text)
			bind(androidButton(c.Key(androidMore), p, T("Retry")), androidMore).OnClick(func() { a.loadHome(lib) })
		case lib.id == local.ID && len(lib.recent) == 0:
			ui.Column(c.Key("empty")).Padding(22).Gap(12).Radius(18).Background(p.sidebar).Children(func() {
				ui.Icon(c, iconNote).Size(27, 27).TextColor(p.accent)
				androidText(c, T("Local Files"), p.text, 23).FontWeight(700)
				ui.Text(c, T("Choose a music source to find songs.")).FontSize(14).TextColor(p.muted)
				bind(androidButton(c.Key("browse-sources"), p, T("Music sources")), "browse-sources").OnClick(openSources)
			})
		default:
			a.androidTracks(c, "recent:", lib.recent, bind)
		}
	case pageBrowse:
		if d := lib.browses[r.id]; d != nil {
			switch {
			case d.page != nil:
				a.androidBrowse(c, lib, d.page, bind, state)
			case d.loading:
				androidText(c, T("Loading…"), p.muted, 15)
			case d.err != "":
				ui.Text(c, d.err).TextColor(p.text)
				bind(androidButton(c.Key(androidMore), p, T("Retry")), androidMore).OnClick(func() { a.loadBrowse(lib, r.id, true) })
			}
		}
	case pageSearch:
		a.androidResults(c, lib, r, bind, state)
	case pageMobileLibrary:
		a.androidLibrary(c, lib, bind)
	case pagePlaylist:
		a.androidPlaylist(c, lib, r.id, bind)
	case pageAlbum:
		a.androidAlbum(c, lib, r.id, bind)
	case pageArtist:
		a.androidArtist(c, lib, r.id, bind)
	case pageShow:
		a.androidShow(c, lib, r.id, bind)
	case pageLiked:
		a.androidLiked(c, lib, bind)
	case pageSavedAlbums:
		a.androidSavedAlbums(c, lib, bind)
	}
}

func (a *app) androidResults(c *ui.Context, lib *library, r route, bind func(ui.Element, string) ui.Element, state *androidFocus) {
	data := lib.searches[r]
	if data == nil {
		return
	}
	p := a.pal
	androidText(c, T("Songs"), p.text, 22).FontWeight(700)
	tracks := data.res.Tracks
	a.androidTracks(c, "track:", tracks, bind)
	switch {
	case data.page.loading:
		androidText(c, T("Loading…"), p.muted, 15)
	case data.page.err != "":
		ui.Text(c, data.page.err).TextColor(p.text)
		bind(androidButton(c.Key(androidMore), p, T("Retry")), androidMore).OnClick(func() {
			state.wanted = androidSearch
			a.moreResults(lib, r, data)
		})
	case data.page.loaded && len(tracks) == 0:
		androidText(c, T("Nothing found"), p.muted, 15)
	case data.page.more:
		bind(androidButton(c.Key(androidMore), p, T("More")), androidMore).OnClick(func() {
			state.wanted = androidSearch
			if len(tracks) > 0 && !tracks[len(tracks)-1].Unavailable {
				state.wanted = "track:" + strconv.Itoa(len(tracks)-1)
			}
			a.moreResults(lib, r, data)
		})
	}
}

func (a *app) androidSources(c *ui.Context, bind func(ui.Element, string) ui.Element, state *androidFocus, wide bool) {
	p := a.pal
	columns := 2
	if wide {
		columns = androidTVSourceColumns
	}
	ui.Scroll(c.Key("sources")).Grow(1).MinHeight(0).Gap(12).Padding(18).Children(func() {
		androidText(c, T("Music sources"), p.text, 24).FontWeight(700)
		for i := 0; i < len(a.libs); i += columns {
			ui.Row(c.Key(i)).Gap(9).Children(func() {
				for _, lib := range a.libs[i:min(i+columns, len(a.libs))] {
					id := "source:" + lib.id
					b := ui.ButtonBase(c.Key(id)).Grow(1).MinWidth(0).MinHeight(60).
						Background(p.sidebar).Radius(13).Padding(7).AlignItems(ui.Center).Gap(7).Label(lib.name())
					if lib == a.library {
						b.Background(p.accent.Alpha(0.10).Over(p.sidebar))
					}
					bind(b, id).OnClick(func() {
						if lib == a.library && a.route.page == pagePlugins {
							a.open(route{page: pageHome, src: lib.id})
						} else {
							a.switchSource(lib.id)
						}
						state.choosingSource = false
						state.wanted = androidSource
					}).Children(func() {
						if lib.id == local.ID {
							ui.Box(c).Size(28, 28).Shrink(0).Radius(8).Background(p.bg).
								AlignItems(ui.Center).Justify(ui.Center).Children(func() {
								ui.Icon(c, iconFolder).Size(17, 17).TextColor(p.muted)
							})
						} else {
							a.pluginTile(c, lib)
						}
						androidText(c, lib.name(), p.text, 13).FontWeight(600)
					})
				}
			})
		}
		if a.mobileSourcesInstalling {
			androidText(c, T("Installing default sources…"), p.muted, 14)
		} else if a.mobileSourceFailures > 0 {
			ui.Text(c, T("Some default sources could not be installed.")).FontSize(14).TextColor(p.muted)
			bind(androidButton(c.Key("source-retry"), p, T("Retry")), "source-retry").OnClick(a.installPlatformSources)
		}
		bind(androidButton(c.Key(androidRepo), p, T("Install from GitHub")), androidRepo).OnClick(a.askForRepo)
	})
}

func (a *app) androidOpenBrowse(lib *library, page string, state *androidFocus) {
	state.wanted = androidSource
	a.open(route{page: pageBrowse, src: lib.id, id: page})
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
	b := ui.ButtonBase(c).MinHeight(44).Padding(7, 14).Radius(11).
		AlignItems(ui.Center).Justify(ui.Center).Background(p.sidebar).Label(label)
	if b.Hovered() || b.Pressed() {
		b.Background(p.press.Over(p.sidebar))
	}
	b.Children(func() {
		androidText(c, label, p.text, 14).FontWeight(600)
	})
	return b
}

func androidText(c *ui.Context, label string, color ui.Color, size float32) ui.Element {
	return ui.Text(c, label).SingleLine().Shrink(1).MinWidth(0).FontSize(size).TextColor(color)
}
