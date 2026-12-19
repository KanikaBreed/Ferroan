The persistent mixed-grid check, `cargo xtask live persistent-grid-check`,
executes `live up grid --region ferroan` as a separate process and parses its
printed login URL and credential file path. Two fresh bot logins require
LogoutReply and bounded GridUser/Presence cleanup between sessions. It then
executes `live down` and verifies the recorded processes and their TCP/UDP
listeners are gone. This runs in the live CI job; viewer rendering remains a
maintainer check.
