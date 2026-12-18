# Security

Jelly is a lock screen, a clipboard keeper and the program that sees every
key, so holes matter.

**Report one in private**: on GitHub, open the repository's *Security* tab
and choose *Report a vulnerability*. Please do not open a public issue for
it. You should hear back within a week.

Worth a report, among others:

- anything shown, typed into or started while the screen is locked
- a sandboxed app (Flatpak) reading the screen, the clipboard or keys
- another user of the machine reaching the socket in `$XDG_RUNTIME_DIR`
- the updater installing something other than this repository

Known and by design: programs that run as you, outside a sandbox, can take
screenshots and start commands through Jelly's socket, as they can with most
Wayland compositors of this kind.

Only the newest commit on `main` gets fixes.
