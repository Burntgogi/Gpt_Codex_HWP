//! UTF-16 Aho-Corasick matcher. One isolated wasm instance per request.
//! Build using scripts/build-search-core.mjs. There are no host imports.
#![no_std]

use core::ptr::addr_of_mut;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

include!("matcher.rs");

static mut MATCHER: Matcher = INITIAL;

// SAFETY: this module is compiled for single-threaded wasm32 only. No imports
// can re-enter these functions. The host writes only block, between calls.
fn with_matcher<T>(f: impl FnOnce(&mut Matcher) -> T) -> T {
    unsafe { f(&mut *addr_of_mut!(MATCHER)) }
}

#[no_mangle]
pub extern "C" fn buffer() -> *mut u16 {
    with_matcher(|m| m.block.as_mut_ptr())
}
#[no_mangle]
pub extern "C" fn add(len: usize) -> u16 {
    with_matcher(|m| m.add(len))
}
#[no_mangle]
pub extern "C" fn build() {
    with_matcher(Matcher::build);
}
#[no_mangle]
pub extern "C" fn scan(len: usize) {
    with_matcher(|m| m.scan(len));
}
#[no_mangle]
pub extern "C" fn count(id: usize) -> u32 {
    with_matcher(|m| m.hits[id].count)
}
#[no_mangle]
pub extern "C" fn first(id: usize) -> u32 {
    with_matcher(|m| m.hits[id].first)
}

mod geometry;

// Both coordinates use full 32-bit words; the host decodes a single bigint.
#[no_mangle]
pub extern "C" fn fit_image(w: u32, h: u32, width: u32, height: u32) -> u64 {
    if w == 0 || h == 0 || width == 0 || height == 0 {
        return 0;
    }
    let (x, y) = geometry::fit(w, h, width, height);
    (u64::from(x) << 32) | u64::from(y)
}
