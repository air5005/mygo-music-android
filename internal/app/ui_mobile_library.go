package app

import (
	"slices"
	"strconv"
	"strings"

	"github.com/egoist/mygo/ui"

	"mygo-music/internal/i18n"
	"mygo-music/internal/local"
	"mygo-music/internal/music"
)

type androidCatalogItem struct {
	name, image, detail string
	icon                *ui.SVG
	open                func()
}

func androidCatalogWidth(c *ui.Context) float32 {
	w, h := c.Size()
	if w >= 720 && h >= 400 {
		w -= 196 + 2*26
	} else {
		w -= 2 * 18
	}
	return w
}

func (a *app) androidBrowse(c *ui.Context, lib *library, page *music.Browse, bind func(ui.Element, string) ui.Element, state *androidFocus) {
	p := a.pal
	if page.Title != "" || page.Subtitle != "" || page.Description != "" {
		var icon *ui.SVG
		if page.ImageURL != "" {
			icon = iconUser
		}
		a.androidCatalogHeading(c.Key("browse-heading"), page.Title, page.Subtitle, page.Description, page.ImageURL, icon, nil)
	}
	openBrowse := func(id string) { a.androidOpenBrowse(lib, id, state) }
	for i, section := range page.Sections {
		key := "section:" + strconv.Itoa(i) + ":"
		ui.Column(c.Key(key)).Gap(8).Margin(0, 0, 12, 0).Children(func() {
			if section.Title != "" {
				androidText(c.Key("heading"), section.Title, p.text, 19).FontWeight(700)
			}
			items := a.androidCollectionItems(lib, section.Playlists, section.Albums, section.Artists)
			for _, show := range section.Shows {
				if lib.can("show") && show.ID != "" {
					items = append(items, androidCatalogItem{show.Name, show.ImageURL, show.Publisher, iconPodcast, func() {
						a.open(route{page: pageShow, src: lib.id, id: show.ID})
					}})
				}
			}
			count := len(section.Tracks) + len(items) + len(section.Links) + len(section.Stations)
			firstTrack := 0
			if i == 0 && a.route.page == pageHome {
				if len(items) > 0 && items[0].image != "" {
					a.androidFeatured(c, key+"featured", items[0], iconForward, bind)
					items = items[1:]
				} else if len(section.Tracks) > 0 {
					track := section.Tracks[0]
					if track.Album.ImageURL != "" && !track.Unavailable {
						item := androidCatalogItem{track.Name, track.Album.ImageURL, track.ArtistNames(), iconNote, func() {
							a.pl.PlayTrack(section.Tracks, 0)
						}}
						a.androidFeatured(c, key+"track:0", item, iconPlay, bind)
						firstTrack = 1
					}
				}
			}
			a.androidTrackRows(c, key+"track:", section.Tracks, firstTrack, bind)
			a.androidCatalogCards(c, key+"card:", items, bind)
			for j, station := range section.Stations {
				id := key + "station:" + strconv.Itoa(j)
				item := androidCatalogItem{station.Name, station.ImageURL, station.Description, iconRadio, func() { a.playStation(lib, &station) }}
				a.androidCatalogLink(c, id, item, bind)
			}
			for j, link := range section.Links {
				id := key + "link:" + strconv.Itoa(j)
				item := androidCatalogItem{link.Title, link.ImageURL, link.Subtitle, iconForward, func() { openBrowse(link.Page) }}
				a.androidCatalogLink(c, id, item, bind)
			}
			if section.MorePage != "" {
				id := key + "more"
				bind(androidButton(c.Key(id), p, T("See All")), id).OnClick(func() { openBrowse(section.MorePage) })
			}
			if section.Empty != "" && count == 0 {
				ui.Text(c, section.Empty).FontSize(14).TextColor(p.muted)
			}
		})
	}
	if len(page.Sections) == 0 {
		a.androidCatalogMessage(c, T("Nothing here yet"), iconNote)
	}
}

func (a *app) androidTracks(c *ui.Context, prefix string, tracks []music.Track, bind func(ui.Element, string) ui.Element) {
	a.androidTrackRows(c, prefix, tracks, 0, bind)
}

func (a *app) androidTrackRows(c *ui.Context, prefix string, tracks []music.Track, first int, bind func(ui.Element, string) ui.Element) {
	if first == len(tracks) {
		return
	}
	p := a.pal
	current := a.pl.Current()
	_, height := c.Size()
	ui.Column(c.Key(prefix)).Gap(2).Children(func() {
		for i := first; i < len(tracks); i++ {
			track := tracks[i]
			id := prefix + strconv.Itoa(i)
			active := sameTrack(current, &track)
			title := p.text
			if active {
				title = p.accent
			}
			if track.Unavailable {
				title = p.muted
			}
			row := ui.ButtonBase(c.Key(id)).Row().AlignItems(ui.Center).Gap(11).Padding(4, 9).
				MinHeight(48).Radius(9).Label(track.Name).Disabled(track.Unavailable)
			switch {
			case active:
				row.Background(p.accent.Alpha(0.12).Over(p.bg))
			case row.Hovered() || row.Pressed():
				row.Background(p.press.Over(p.bg))
			case i%2 == 0:
				row.Background(p.hover.Over(p.bg))
			}
			if !track.Unavailable {
				bind(row, id).OnClick(func() { a.pl.PlayTrack(tracks, i) })
			}
			// Keep remote focus targets for the entire list, while fetching
			// artwork only for the first screen and rows near the viewport.
			image := ""
			if b := row.Bounds(); i < 12 || b.H > 0 && b.Y+b.H >= -144 && b.Y <= height+144 {
				image = track.Album.ImageURL
			}
			row.Children(func() {
				a.cover(c.Key("cover"), image, 80, 38, 7)
				ui.Column(c.Key("labels")).Grow(1).Shrink(1).MinWidth(0).Gap(2).Children(func() {
					androidText(c, track.Name, title, 14.5).FontWeight(600)
					if who := track.ArtistNames(); who != "" {
						androidText(c, who, p.muted, 12.5)
					}
				})
				if track.Duration > 0 {
					androidText(c, clock(track.Length()), p.muted, 12.5).Shrink(0)
				}
			})
		}
	})
}

func (a *app) androidCollectionItems(lib *library, playlists []music.Playlist, albums []music.Album, artists []music.Artist) []androidCatalogItem {
	items := make([]androidCatalogItem, 0, len(playlists)+len(albums)+len(artists))
	for _, pl := range playlists {
		if lib.can("playlist") && pl.ID != "" {
			items = append(items, androidCatalogItem{pl.Name, pl.ImageURL, playlistLine(&pl), iconPlaylist, func() {
				a.open(route{page: pagePlaylist, src: lib.id, id: pl.ID})
			}})
		}
	}
	for _, album := range albums {
		if lib.can("album") && album.ID != "" {
			items = append(items, androidCatalogItem{album.Name, album.ImageURL, artistNames(album.Artists), iconAlbum, func() {
				a.open(route{page: pageAlbum, src: lib.id, id: album.ID})
			}})
		}
	}
	for _, artist := range artists {
		if lib.can("artist") && artist.ID != "" {
			items = append(items, androidCatalogItem{artist.Name, artist.ImageURL, "", iconUser, func() {
				a.open(route{page: pageArtist, src: lib.id, id: artist.ID})
			}})
		}
	}
	return items
}

func (a *app) androidCatalogCover(c *ui.Context, image string, px int, radius float32, icon *ui.SVG, iconSize float32) {
	p := a.pal
	bmp := bitmap(a.art.get(sized(image, px), false))
	cover := ui.Box(c).Absolute().Top(0).Bottom(0).Left(0).Right(0).Center().Radius(radius)
	in := artIn(cover, bmp)
	if in < 1 {
		cover.Background(p.accent.Alpha(0.10).Over(p.sidebar))
	}
	cover.Children(func() {
		if icon != nil && in < 1 {
			ui.Icon(c, icon).Size(iconSize, iconSize).TextColor(p.accent).Opacity(1 - in)
		}
		artImage(c, bmp, radius, in)
	})
}

func (a *app) androidCatalogLabels(c *ui.Context, name, detail string, titleSize float32) {
	p := a.pal
	ui.Column(c).MinWidth(0).Shrink(1).Gap(2).Children(func() {
		ui.Text(c, name).FontSize(titleSize).FontWeight(700).TextColor(p.text).MaxLines(2).LineHeight(1.15)
		if detail != "" {
			androidText(c, detail, p.muted, 12.5)
		}
	})
}

func (a *app) androidCatalogCards(c *ui.Context, prefix string, items []androidCatalogItem, bind func(ui.Element, string) ui.Element) {
	if len(items) == 0 {
		return
	}
	p := a.pal
	cols := max(2, min(5, int((androidCatalogWidth(c)+10)/150)))
	ui.Grid(c.Key(prefix)).Columns(cols).GapX(10).GapY(10).Children(func() {
		for i, item := range items {
			id := prefix + strconv.Itoa(i)
			b := ui.ButtonBase(c.Key(id)).Column().AlignItems(ui.Stretch).Justify(ui.Start).Gap(8).MinWidth(0).
				Padding(7, 7, 9, 7).Radius(13).Background(p.sidebar).Label(item.name)
			if b.Hovered() || b.Pressed() {
				b.Background(p.press.Over(p.sidebar))
			}
			bind(b, id).OnClick(item.open).Children(func() {
				ui.Box(c.Key("cover")).AspectRatio(1).Children(func() {
					a.androidCatalogCover(c, item.image, 400, 9, item.icon, 28)
				})
				a.androidCatalogLabels(c, item.name, item.detail, 14)
			})
		}
	})
}

func (a *app) androidFeatured(c *ui.Context, id string, item androidCatalogItem, action *ui.SVG, bind func(ui.Element, string) ui.Element) {
	p := a.pal
	size := max(76, min(128, androidCatalogWidth(c)*0.24))
	fill := p.accent.Alpha(0.10).Over(p.sidebar)
	b := ui.ButtonBase(c.Key(id)).Row().AlignItems(ui.Center).Gap(12).Padding(11).
		Radius(16).Background(fill).Label(item.name)
	if b.Hovered() || b.Pressed() {
		b.Background(p.press.Over(fill))
	}
	bind(b, id).OnClick(item.open).Children(func() {
		ui.Box(c.Key("cover")).Size(size, size).Shrink(0).Children(func() {
			a.androidCatalogCover(c, item.image, 240, 11, item.icon, 28)
		})
		ui.Box(c).Grow(1).MinWidth(0).Children(func() { a.androidCatalogLabels(c, item.name, item.detail, 21) })
		ui.Icon(c, action).Size(19, 19).Shrink(0).TextColor(p.accent)
	})
}

func (a *app) androidCatalogLink(c *ui.Context, id string, item androidCatalogItem, bind func(ui.Element, string) ui.Element) {
	p := a.pal
	b := ui.ButtonBase(c.Key(id)).Row().MinHeight(50).Gap(10).Padding(6, 10).Radius(10).
		AlignItems(ui.Center).Background(p.sidebar).Label(item.name)
	if b.Hovered() || b.Pressed() {
		b.Background(p.press.Over(p.sidebar))
	}
	bind(b, id).OnClick(item.open).Children(func() {
		if item.icon != nil {
			ui.Box(c.Key("cover")).Size(32, 32).Shrink(0).Children(func() {
				a.androidCatalogCover(c, item.image, 80, 7, item.icon, 16)
			})
		}
		ui.Box(c).Grow(1).MinWidth(0).Children(func() { a.androidCatalogLabels(c, item.name, item.detail, 14) })
		ui.Icon(c, iconForward).Size(15, 15).Shrink(0).TextColor(p.muted)
	})
}

func (a *app) androidLibrary(c *ui.Context, lib *library, bind func(ui.Element, string) ui.Element) {
	link := func(id, name string, icon *ui.SVG, page route) {
		page.src = lib.id
		a.androidCatalogLink(c, "library:"+id, androidCatalogItem{name: name, icon: icon, open: func() { a.open(page) }}, bind)
	}
	if lib.id == local.ID {
		hasMusic := lib.home != nil && slices.ContainsFunc(lib.home.Sections, func(section music.Section) bool {
			return len(section.Tracks)+len(section.Albums) > 0
		})
		switch {
		case a.local != nil && a.local.Scanning():
			a.androidCatalogMessage(c, T("Looking for music…"), iconFolder)
		case lib.homeLoading && !hasMusic:
			a.androidCatalogMessage(c, T("Loading…"), nil)
		case !hasMusic:
			a.androidCatalogMessage(c, T("No music found"), iconFolder)
		default:
			link("songs", T("Songs"), iconNote, route{page: pageBrowse, id: "songs"})
			link("albums", T("Albums"), iconAlbum, route{page: pageBrowse, id: "albums"})
			link("artists", T("Artists"), iconUser, route{page: pageBrowse, id: "artists"})
		}
	}
	if lib.can("liked") {
		link("liked", a.builtinTitle("liked"), iconHeartFill, route{page: pageLiked})
	}
	if lib.can("savedAlbums") {
		link("saved-albums", a.builtinTitle("savedAlbums"), iconAlbum, route{page: pageSavedAlbums})
	}
	if len(lib.recent) > 0 {
		androidText(c, T("Recently Played"), a.pal.text, 19).FontWeight(700).Margin(10, 0, 0, 0)
		a.androidTracks(c, "recent:", lib.recent, bind)
	}
	items := a.androidCollectionItems(lib, lib.mine, nil, nil)
	items = append(items, a.androidCollectionItems(lib, lib.saved, nil, nil)...)
	if len(items) > 0 {
		androidText(c, T("Playlists"), a.pal.text, 19).FontWeight(700).Margin(10, 0, 0, 0)
		a.androidCatalogCards(c, "library:playlist:", items, bind)
	} else if lib.id != local.ID && len(lib.recent) == 0 && !lib.can("liked") && !lib.can("savedAlbums") {
		a.androidCatalogMessage(c, T("Nothing here yet"), iconPlaylist)
	}
}

func (a *app) androidCatalogHeading(c *ui.Context, name, detail, description, image string, icon *ui.SVG, actions func()) {
	p := a.pal
	width := androidCatalogWidth(c)
	actionsBesideCover := width >= 490 && icon != nil
	ui.Column(c).Gap(10).Padding(12).Radius(16).Background(p.sidebar).Children(func() {
		ui.Row(c.Key("summary")).Gap(14).AlignItems(ui.Center).Children(func() {
			if icon != nil {
				size := max(82, min(152, width*0.27))
				ui.Box(c.Key("cover")).Size(size, size).Shrink(0).Children(func() {
					a.androidCatalogCover(c, image, 400, 12, icon, size*0.36)
				})
			}
			ui.Column(c.Key("details")).Grow(1).Shrink(1).MinWidth(0).Gap(5).Children(func() {
				if name != "" {
					ui.Text(c, name).FontSize(25).FontWeight(800).TextColor(p.text).MaxLines(2).LineHeight(1.15)
				}
				if detail != "" {
					ui.Text(c, detail).FontSize(13).TextColor(p.muted).MaxLines(2)
				}
				if actions != nil && actionsBesideCover {
					ui.Row(c.Key("actions")).Wrap().Gap(8).Margin(5, 0, 0, 0).Children(actions)
				}
			})
		})
		if description = strings.TrimSpace(description); description != "" {
			ui.Text(c, description).FontSize(13).TextColor(p.muted).MaxLines(2).LineHeight(1.4)
		}
		if actions != nil && !actionsBesideCover {
			ui.Row(c.Key("actions")).Wrap().Gap(8).Children(actions)
		}
	})
}

func (a *app) androidCatalogMessage(c *ui.Context, message string, icon *ui.SVG) {
	p := a.pal
	ui.Row(c).Gap(10).AlignItems(ui.Center).Padding(12).MinHeight(50).Radius(10).Background(p.sidebar).Children(func() {
		if icon != nil {
			ui.Icon(c, icon).Size(20, 20).TextColor(p.accent)
		}
		ui.Text(c, message).MinWidth(0).Shrink(1).FontSize(14).TextColor(p.muted).MaxLines(3)
	})
}

func (a *app) androidCatalogLoad(c *ui.Context, err string, next func(), bind func(ui.Element, string) ui.Element) {
	if err == "" {
		a.androidCatalogMessage(c, T("Loading…"), nil)
		return
	}
	a.androidCatalogMessage(c, err, nil)
	bind(androidButton(c.Key("catalog:retry"), a.pal, T("Retry")), "catalog:retry").OnClick(next)
}

func (a *app) androidCatalogAction(c *ui.Context, id, label string, icon *ui.SVG, primary bool, bind func(ui.Element, string) ui.Element, click func()) {
	p := a.pal
	bg, fg := p.bg, p.text
	if primary {
		bg, fg = p.accent, p.onAccent
	}
	b := ui.ButtonBase(c.Key(id)).Row().MinHeight(48).PaddingX(13).Radius(999).Gap(7).
		AlignItems(ui.Center).Label(label).Background(bg).TextColor(fg)
	if b.Hovered() || b.Pressed() {
		b.Background(p.press.Over(bg))
	}
	bind(b, id).OnClick(click).Children(func() {
		ui.Icon(c, icon).Size(15, 15)
		androidText(c, label, fg, 14).FontWeight(600)
	})
}

func (a *app) androidQueueActions(c *ui.Context, tracks []music.Track, bind func(ui.Element, string) ui.Element) {
	if !slices.ContainsFunc(tracks, func(track music.Track) bool { return !track.Unavailable }) {
		return
	}
	a.androidCatalogAction(c, "catalog:play", T("Play"), iconPlay, true, bind, func() {
		if a.pl.Shuffle() {
			a.pl.ToggleShuffle()
		}
		a.pl.PlayQueue(tracks, firstPlayable(tracks))
	})
	a.androidCatalogAction(c, "catalog:shuffle", T("Shuffle"), iconShuffle, false, bind, func() {
		a.pl.PlayShuffled(tracks)
	})
}

func androidCatalogMeta(details ...string) string {
	var available []string
	for _, value := range details {
		if value != "" {
			available = append(available, value)
		}
	}
	return strings.Join(available, " · ")
}

func (a *app) androidPlaylist(c *ui.Context, lib *library, id string, bind func(ui.Element, string) ui.Element) {
	pl := lib.playlists[id]
	if pl == nil {
		a.androidCatalogLoad(c, lib.plErr[id], func() { a.loadPlaylist(lib, id, false) }, bind)
		return
	}
	meta := androidCatalogMeta(pl.Owner, i18n.Songs(len(pl.Tracks)))
	a.androidCatalogHeading(c.Key("playlist-heading"), pl.Name, meta, pl.Description, pl.ImageURL, iconPlaylist, func() {
		a.androidQueueActions(c, pl.Tracks, bind)
		if a.savable(pl) {
			icon, label := iconPlus, TC("Save", "library")
			if a.isSaved(pl) {
				icon, label = iconCheck, T("Saved")
			}
			a.androidCatalogAction(c, "catalog:save", label, icon, false, bind, func() { a.toggleSaved(*pl) })
		}
	})
	a.androidTracks(c, "track:", pl.Tracks, bind)
	if len(pl.Tracks) == 0 {
		a.androidCatalogMessage(c, T("Nothing here yet"), iconNote)
	}
}

func (a *app) androidAlbum(c *ui.Context, lib *library, id string, bind func(ui.Element, string) ui.Element) {
	d := lib.albums[id]
	if d == nil {
		a.androidCatalogLoad(c, "", nil, bind)
		return
	}
	if d.album == nil {
		a.androidCatalogLoad(c, d.err, func() { a.loadAlbum(lib, id) }, bind)
		return
	}
	album, tracks := d.album.Album, d.album.Tracks
	meta := androidCatalogMeta(artistNames(album.Artists), i18n.Songs(len(tracks)))
	a.androidCatalogHeading(c.Key("album-heading"), album.Name, meta, "", album.ImageURL, iconAlbum, func() {
		a.androidQueueActions(c, tracks, bind)
		if lib.can("saveAlbum") {
			icon, label := iconPlus, TC("Save", "library")
			if album.Saved {
				icon, label = iconCheck, T("Saved")
			}
			a.androidCatalogAction(c, "catalog:save", label, icon, false, bind, func() { a.toggleAlbumSaved(lib, d) })
		}
	})
	a.androidTracks(c, "track:", tracks, bind)
}

func (a *app) androidArtist(c *ui.Context, lib *library, id string, bind func(ui.Element, string) ui.Element) {
	d := lib.artists[id]
	if d == nil {
		a.androidCatalogLoad(c, "", nil, bind)
		return
	}
	if d.page == nil {
		a.androidCatalogLoad(c, d.err, func() { a.loadArtist(lib, id) }, bind)
		return
	}
	artist, tracks := d.page.Artist, d.page.Tracks
	a.androidCatalogHeading(c.Key("artist-heading"), artist.Name, "", "", artist.ImageURL, iconUser, func() {
		a.androidQueueActions(c, tracks, bind)
	})
	a.androidTracks(c, "track:", tracks, bind)
	if len(d.page.Albums) > 0 {
		androidText(c, T("Albums"), a.pal.text, 19).FontWeight(700).Margin(10, 0, 0, 0)
		a.androidCatalogCards(c, "artist:album:", a.androidCollectionItems(lib, nil, d.page.Albums, nil), bind)
	}
}

func (a *app) androidLiked(c *ui.Context, lib *library, bind func(ui.Element, string) ui.Element) {
	tracks := lib.likedList
	a.androidCatalogHeading(c.Key("liked-heading"), a.builtinTitle("liked"), i18n.Songs(len(tracks)), "", "", iconHeartFill, func() {
		a.androidQueueActions(c, tracks, bind)
	})
	a.androidTracks(c, "track:", tracks, bind)
	if lib.likedPaged.loaded && len(tracks) == 0 {
		a.androidCatalogMessage(c, T("Songs you like will show here"), iconNote)
	}
	a.androidCatalogFoot(c, lib.likedPaged, func() { a.loadLikedPage(lib) }, bind)
}

func (a *app) androidSavedAlbums(c *ui.Context, lib *library, bind func(ui.Element, string) ui.Element) {
	a.androidCatalogCards(c, "saved:album:", a.androidCollectionItems(lib, nil, lib.savedAlbums, nil), bind)
	if lib.savedAlbumsPaged.loaded && len(lib.savedAlbums) == 0 {
		a.androidCatalogMessage(c, T("Albums you save will show here"), iconAlbum)
	}
	a.androidCatalogFoot(c, lib.savedAlbumsPaged, func() { a.loadSavedAlbums(lib) }, bind)
}

func (a *app) androidShow(c *ui.Context, lib *library, id string, bind func(ui.Element, string) ui.Element) {
	d := lib.shows[id]
	if d == nil {
		a.androidCatalogLoad(c, "", nil, bind)
		return
	}
	if d.show != nil {
		show := d.show
		a.androidCatalogHeading(c.Key("podcast-heading"), show.Name, show.Publisher, show.Description, show.ImageURL, iconPodcast, func() {
			a.androidQueueActions(c, d.episodes, bind)
		})
		a.androidTracks(c, "track:", d.episodes, bind)
	}
	a.androidCatalogFoot(c, d.page, func() { a.loadEpisodes(lib, id) }, bind)
}

func (a *app) androidCatalogFoot(c *ui.Context, page paged, next func(), bind func(ui.Element, string) ui.Element) {
	switch {
	case page.loading || page.err != "":
		a.androidCatalogLoad(c, page.err, next, bind)
	case page.more:
		bind(androidButton(c.Key("catalog:more"), a.pal, T("More")), "catalog:more").OnClick(next)
	}
}
