// SPDX-License-Identifier: AGPL-3.0-or-later
//! fast Community's console companion: install it as fast.com next to
//! fast.exe, so `fast check FILE` in a console waits and prints there.

fn main() {
    std::process::exit(fast::console_main(&fast::ext::COMMUNITY));
}
