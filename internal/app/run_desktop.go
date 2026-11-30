//go:build !android

package app

import "github.com/egoist/mygo"

func (*app) configurePlatformWindow(*mygo.WindowOptions) {}

func (*app) installPlatformSources() {}
