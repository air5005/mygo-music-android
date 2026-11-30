package plugin

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"
)

type starterSource struct {
	id      string
	version string
	digest  string
	release Release
}

// These only identify archives hosted by their authors. Their contents are
// downloaded into the listener's plugin folder on Android, not put in the APK.
var androidStarterSources = []starterSource{
	{
		id:      "netease",
		version: "1.0.0",
		digest:  "082860f1c943fffbd420cb1b60c1a3fae39966f1af906f98caae4712a5153ee0",
		release: Release{
			Repo:    "hubandad/mygo-music-netease",
			Version: "v1.0.0",
			url:     "https://github.com/hubandad/mygo-music-netease/releases/download/v1.0.0/mygo-music-netease-1.0.0.zip",
		},
	},
	{
		id:      "bilibili",
		version: "0.4.2",
		digest:  "e064e5046b2ce85ac31da8a1c49dcd17100d65e6a0bf384fd07c7388a5330e95",
		release: Release{
			Repo:    "GentleM4dman/mygo-music-bilibili",
			Version: "v0.4.2",
			url:     "https://codeload.github.com/GentleM4dman/mygo-music-bilibili/zip/43d15cca5f2eb3616bb7718a752b8e240b6c5cc5",
		},
	},
	{
		id:      "kugou-lite",
		version: "1.5.1",
		digest:  "6aba7d51c1f0a9495556b4f9096b5ff8e28b1ac6ec1d40807b8b6c3eb82445db",
		release: Release{
			Repo:    "bitbyte404/mygo-music-kugou-lite",
			Version: "v1.5.1",
			url:     "https://codeload.github.com/bitbyte404/mygo-music-kugou-lite/zip/e9c234f5abb6caa2fc73829bca225f863108ade8",
		},
	},
	{
		id:      "migu",
		version: "0.2.4",
		digest:  "b69b8eb9e50fb887e5d3a4234873a653ce5a5b8af9e684105de22a9089d72866",
		release: Release{
			Repo:    "Maker-World/MygoMusicMigu",
			Version: "v0.2.4",
			url:     "https://github.com/Maker-World/MygoMusicMigu/releases/download/v0.2.4/mygo-music-migu-0.2.4.zip",
		},
	},
	{
		id:      "qqmusic",
		version: "0.3.5",
		digest:  "582a22a363c22c8895e5157e10888495f090445ab22dc6237fc745ad111e2d01",
		release: Release{
			Repo:    "Lorpaves/mygo-music-qqmusic",
			Version: "v0.3.5",
			url:     "https://github.com/Lorpaves/mygo-music-qqmusic/releases/download/v0.3.5/plugin.zip",
		},
	},
	{
		id:      "mygo-queyue",
		version: "0.1.0",
		digest:  "f4b9574b3cc763aa85372c9d87678d7ece2d5609e70aff82c98de162b26bc3d2",
		release: Release{
			Repo:    "popeyelau/mygo-queyue",
			Version: "76ec66a1e354",
			url:     "https://codeload.github.com/popeyelau/mygo-queyue/zip/76ec66a1e35447f97c042d851b9fc07a5a5c93cd",
		},
	},
	{
		id:      "bodian",
		version: "0.3.3",
		digest:  "13d0ad894674a90e5ad9de68cdddee073a0d4f1fe10dae1838a9eb4d5c6c53e0",
		release: Release{
			Repo:    "amqsy/mygo-music-bodian",
			Version: "v0.3.3",
			url:     "https://github.com/amqsy/mygo-music-bodian/releases/download/v0.3.3/bodian-v0.3.3.zip",
		},
	},
	{
		id:      "incompetech",
		version: "0.2.2",
		digest:  "64b5a0de415d3f267ca0a89cb645f7ea6a50bd6d92e2cffbfed135118439aa9d",
		release: Release{
			Repo:    "Jimmyzzt/mygo-music-incompetech",
			Version: "v0.2.2",
			url:     "https://github.com/Jimmyzzt/mygo-music-incompetech/releases/download/v0.2.2/mygo-music-incompetech.zip",
		},
	},
	{
		id:      "roamdial",
		version: "0.1.0",
		digest:  "8d18451e308f233eaf2cadd95e22f114351c6c216e626373f342f68a92ddfe6b",
		release: Release{
			Repo:    "GYRYEZ/mygo-music-roamdial",
			Version: "54a64dff2b58",
			url:     "https://codeload.github.com/GYRYEZ/mygo-music-roamdial/zip/54a64dff2b58f590c898bd682360ca3c7205d0f0",
		},
	},
}

var installStartersMu sync.Mutex

// InstallAndroidStarterSources installs the pinned first-run sources on Android.
// A source that fails is retried next time. A source the listener removed stays
// removed. onInstalled is run for each new source, serially, after it is on disk.
func InstallAndroidStarterSources(ctx context.Context, dir string, onInstalled func(id string)) []error {
	if runtime.GOOS != "android" {
		return nil
	}
	return installStarterSources(ctx, dir, androidStarterSources, func(ctx context.Context, source starterSource, dir string) (*Pending, error) {
		return fetchRelease(ctx, &source.release, dir, source.digest)
	}, onInstalled)
}

type starterFetcher func(context.Context, starterSource, string) (*Pending, error)

func installStarterSources(ctx context.Context, dir string, sources []starterSource, fetch starterFetcher, onInstalled func(string)) []error {
	installStartersMu.Lock()
	defer installStartersMu.Unlock()

	state := filepath.Join(dir, ".android-starter-sources")
	if err := os.MkdirAll(state, 0o700); err != nil {
		return []error{err}
	}

	type outcome struct {
		id        string
		installed bool
		err       error
	}
	results := make(chan outcome, len(sources))
	for _, source := range sources {
		go func() {
			sourceCtx, cancel := context.WithTimeout(ctx, 30*time.Second)
			defer cancel()
			installed, err := installStarterSource(sourceCtx, dir, state, source, fetch)
			results <- outcome{source.id, installed, err}
		}()
	}

	var errs []error
	for range sources {
		result := <-results
		if result.err != nil {
			errs = append(errs, fmt.Errorf("%s: %w", result.id, result.err))
		}
		if result.installed && onInstalled != nil {
			onInstalled(result.id)
		}
	}
	return errs
}

func installStarterSource(ctx context.Context, dir, state string, source starterSource, fetch starterFetcher) (bool, error) {
	marker := filepath.Join(state, source.id)
	if _, err := os.Stat(marker); !errors.Is(err, os.ErrNotExist) {
		return false, err
	}
	if exists, err := hasInstalledStarterID(dir, source.id); err != nil || exists {
		if err != nil {
			return false, err
		}
		return false, os.WriteFile(marker, nil, 0o600)
	}
	if err := ctx.Err(); err != nil {
		return false, err
	}
	p, err := fetch(ctx, source, dir)
	if err != nil {
		return false, err
	}
	defer p.Discard()
	if p.Manifest.ID != source.id || p.Manifest.Version != source.version {
		return false, fmt.Errorf("unexpected plugin %s version %s", p.Manifest.ID, p.Manifest.Version)
	}
	if err := ctx.Err(); err != nil {
		return false, err
	}
	// The listener could have installed this ID while the download was running.
	if exists, err := hasInstalledStarterID(dir, source.id); err != nil || exists {
		if err != nil {
			return false, err
		}
		return false, os.WriteFile(marker, nil, 0o600)
	}
	if err := p.install(dir, false); err != nil {
		return false, err
	}
	return true, os.WriteFile(marker, nil, 0o600)
}

func hasInstalledStarterID(dir, id string) (bool, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return false, err
	}
	for _, entry := range entries {
		if entry.Name() == id {
			return true, nil
		}
		if !entry.IsDir() || strings.HasPrefix(entry.Name(), ".") {
			continue
		}
		var manifest Manifest
		readJSON(filepath.Join(dir, entry.Name(), "plugin.json"), &manifest)
		if manifest.ID == id {
			return true, nil
		}
	}
	return false, nil
}
