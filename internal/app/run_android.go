package app

import (
	"context"
	"log"
	"slices"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"

	"mygo-music/internal/plugin"
)

func (a *app) configurePlatformWindow(options *mygo.WindowOptions) {
	options.MinWidth = 0
	options.MinHeight = 0
	options.Content = ui.View(a.androidView)
}

// installPlatformSources keeps network and archive work off the UI thread.
func (a *app) installPlatformSources() {
	if a.mobileSourcesInstalling {
		return
	}
	a.mobileSourcesInstalling = true
	a.mobileSourceFailures = 0
	ctx, cancel := context.WithCancel(context.Background())
	off := mygo.App.OnBeforeQuit(func(*mygo.QuitEvent) { cancel() })
	go func() {
		defer cancel()
		defer off()
		failures := plugin.InstallAndroidStarterSources(ctx, pluginsDir(), func(id string) {
			a.post(func() {
				if slices.ContainsFunc(a.allLibs, func(l *library) bool { return l.id == id }) {
					return
				}
				if err := a.pluginInstalled(id); err != nil {
					log.Printf("loading default source %s: %v", id, err)
				}
			})
		})
		for _, err := range failures {
			log.Printf("installing default source: %v", err)
		}
		a.post(func() {
			a.mobileSourcesInstalling = false
			a.mobileSourceFailures = len(failures)
		})
	}()
}
