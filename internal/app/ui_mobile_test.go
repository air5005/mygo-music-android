package app

import (
	"testing"

	"github.com/egoist/mygo/ui"

	"mygo-music/internal/music"
)

func TestAndroidRemoteFocus(t *testing.T) {
	order := []string{"source", "query", "search", "result"}
	for _, step := range []struct {
		from  string
		delta int
		want  string
	}{
		{"source", -1, "source"},
		{"query", 1, "search"},
		{"search", 1, "result"},
		{"result", 1, "result"},
		{"result", -1, "search"},
		{"removed-result", 1, "source"},
	} {
		if got := androidFocusTarget(order, step.from, step.delta); got != step.want {
			t.Errorf("focus from %q by %d = %q, want %q", step.from, step.delta, got, step.want)
		}
	}
}

func TestAndroidRemoteSearchAndPlay(t *testing.T) {
	a := newTestApp()
	updates := posts(a)
	asked := make(chan searchRequest, 1)
	fake(a).search = func(query string, kind music.SearchKind, offset int) (*music.SearchResult, error) {
		asked <- searchRequest{query, kind, offset}
		return &music.SearchResult{Tracks: []music.Track{
			{ID: "unavailable", Name: "Unavailable Track", Source: "fake", Unavailable: true},
			{ID: "selected", Name: "Selected Track", Source: "fake"},
		}}, nil
	}
	tt := ui.NewTester(a.androidView, 960, 540)
	tt.Frame()
	tt.Key(0, ui.KeyDown)
	tt.Type("公园")
	tt.Key(0, ui.KeyEnter)
	if got := wait(t, asked, "the remote search"); got != (searchRequest{"公园", music.SearchTracks, 0}) {
		t.Fatalf("searched %+v", got)
	}
	runPost(t, updates)
	tt.Frame()
	tt.Key(0, ui.KeyDown)
	tt.Key(0, ui.KeyEnter)
	if tr := a.pl.Current(); tr == nil || tr.ID != "selected" {
		t.Fatalf("Enter selected %+v", tr)
	}
	tt.Key(0, ui.KeyBack)
	if a.route.page != pageHome {
		t.Fatalf("remote back went to %+v", a.route)
	}
}

func TestAndroidRemoteSourceAndBrowse(t *testing.T) {
	a := newTestApp()
	updates := posts(a)
	s := newFakeSource("radio")
	delete(s.caps, "search")
	lib := addFake(a, s)
	lib.started = true
	lib.home = &music.Browse{Sections: []music.Section{{Links: []music.Link{{Title: "By country", Page: "countries"}}}}}
	s.browse = func(page string) (*music.Browse, error) {
		return &music.Browse{Title: page, Sections: []music.Section{{Tracks: []music.Track{
			{ID: "station-1", Name: "Local Station", Source: "radio"},
		}}}}, nil
	}
	tt := ui.NewTester(a.androidView, 960, 540)
	tt.Frame()
	tt.Key(0, ui.KeyEnter)
	tt.Key(0, ui.KeyDown)
	tt.Key(0, ui.KeyEnter)
	if a.library != lib {
		t.Fatalf("remote selected %s", a.id)
	}
	tt.Key(0, ui.KeyDown)
	tt.Key(0, ui.KeyDown)
	tt.Key(0, ui.KeyEnter)
	if a.route.page != pageBrowse || a.route.id != "countries" {
		t.Fatalf("remote opened %+v", a.route)
	}
	runPost(t, updates)
	tt.Frame()
	tt.Key(0, ui.KeyDown)
	tt.Key(0, ui.KeyDown)
	tt.Key(0, ui.KeyEnter)
	if tr := a.pl.Current(); tr == nil || tr.ID != "station-1" {
		t.Fatalf("Enter selected %+v", tr)
	}
}
