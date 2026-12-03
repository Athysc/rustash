// rustash-rclone: a feature-trimmed build of rclone for the Rustash iCloud
// sidecar (implementation_plan.md §9.4).
//
// Upstream rclone's main.go blank-imports backend/all and cmd/all, which
// registers every backend and command. This file is copied into the pinned
// rclone source tree (as ./rustash/slim/main.go) and built instead of it, so
// only the packages below are linked:
//
//   - backends: local (source side of copies) and iclouddrive
//   - commands: rcd (the sidecar mode), config (for `config encryption set`)
//     and version
//
// The rc endpoints Rustash needs (config/*, operations/*, core/*, job/*) are
// registered by fs/config, fs/operations, fs/rc and fs/rc/jobs, which these
// packages already import.
//
// This is a modified (trimmed) build of rclone, which is MIT licensed:
// https://github.com/rclone/rclone/blob/master/COPYING
package main

import (
	_ "github.com/rclone/rclone/backend/iclouddrive"
	_ "github.com/rclone/rclone/backend/local"
	"github.com/rclone/rclone/cmd"
	_ "github.com/rclone/rclone/cmd/config"
	_ "github.com/rclone/rclone/cmd/rcd"
	_ "github.com/rclone/rclone/cmd/version"
)

func main() {
	cmd.Main()
}
