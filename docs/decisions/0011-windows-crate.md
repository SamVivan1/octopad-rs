# 0011 — `windows` crate for OS actions

**Status:** accepted (M2-02)

**Context:** M2 needs `SendInput`, Core Audio and shell calls on Windows.

**Decision:** use Microsoft's `windows` crate (0.101), declared under
`[target.'cfg(windows)'.dependencies]` of `octopad-core`, with only the feature
flags each task needs (`Win32_UI_Input_KeyboardAndMouse`,
`Win32_UI_WindowsAndMessaging`, `Win32_Foundation`, `Win32_System_*`). All use
sits in `platform/win.rs`; dispatch stays platform-neutral behind
`SystemActions`.

**Consequences:** non-Windows builds do not compile it (M6 adds a Linux
implementation). Unsafe code is limited to `platform/win.rs`, each block with a
safety comment.
