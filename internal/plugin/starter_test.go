package plugin

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"sync"
	"testing"
)

// A failed starter source retries independently, and a successfully installed
// starter source stays removed once the listener takes it away.
func TestStarterSourcesRetryWithoutRestoringRemovedPlugin(t *testing.T) {
	dir := t.TempDir()
	sources := []starterSource{
		{id: "first", version: "1.0.0"},
		{id: "second", version: "2.0.0"},
	}
	var mu sync.Mutex
	attempts := map[string]int{}
	fetch := func(_ context.Context, source starterSource, target string) (*Pending, error) {
		mu.Lock()
		attempts[source.id]++
		fail := source.id == "first" && attempts[source.id] == 1
		mu.Unlock()
		if fail {
			return nil, errors.New("test connection unavailable")
		}
		return starterForTest(t, source, target)
	}
	var installed []string
	onInstalled := func(id string) { installed = append(installed, id) }
	if errs := installStarterSources(t.Context(), dir, sources, fetch, onInstalled); len(errs) != 1 {
		t.Fatalf("first attempt errors = %v, want one", errs)
	}
	if len(installed) != 1 || installed[0] != "second" {
		t.Fatalf("first attempt installed %v; want only second", installed)
	}
	if err := os.RemoveAll(filepath.Join(dir, "second")); err != nil {
		t.Fatal(err)
	}
	if errs := installStarterSources(t.Context(), dir, sources, fetch, onInstalled); len(errs) != 0 {
		t.Fatalf("retry errors = %v", errs)
	}
	if len(installed) != 2 || installed[1] != "first" || attempts["first"] != 2 || attempts["second"] != 1 {
		t.Fatalf("installed %v, attempted %v; want first retried, second untouched", installed, attempts)
	}
	if _, err := os.Stat(filepath.Join(dir, "second")); !os.IsNotExist(err) {
		t.Fatalf("removed source unexpectedly restored: %v", err)
	}
}

// An existing ID in a differently named plugin folder is left alone and is not
// reinstalled if it is later removed.
func TestStarterSourcesPreserveExistingPluginID(t *testing.T) {
	dir := t.TempDir()
	source := starterSource{id: "existing", version: "1.0.0"}
	p, err := starterForTest(t, source, dir)
	if err != nil {
		t.Fatal(err)
	}
	defer p.Discard()
	if err := os.Rename(p.root, filepath.Join(dir, "custom-folder")); err != nil {
		t.Fatal(err)
	}
	fetch := func(context.Context, starterSource, string) (*Pending, error) {
		t.Error("existing plugin should not be downloaded")
		return nil, errors.New("unexpected download")
	}
	for range 2 {
		if errs := installStarterSources(t.Context(), dir, []starterSource{source}, fetch, nil); len(errs) != 0 {
			t.Fatalf("unexpected errors: %v", errs)
		}
		if err := os.RemoveAll(filepath.Join(dir, "custom-folder")); err != nil {
			t.Fatal(err)
		}
	}
}

func starterForTest(t *testing.T, source starterSource, target string) (*Pending, error) {
	t.Helper()
	path := t.TempDir()
	manifest := `{"id":"` + source.id + `","name":"Example","version":"` + source.version + `","main":"index.js"}`
	if err := os.WriteFile(filepath.Join(path, "plugin.json"), []byte(manifest), 0o600); err != nil {
		return nil, err
	}
	if err := os.WriteFile(filepath.Join(path, "index.js"), []byte(`export function search() { return { tracks: [] }; }`), 0o600); err != nil {
		return nil, err
	}
	return Open(path, target)
}
