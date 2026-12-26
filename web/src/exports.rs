#![expect(unsafe_code, reason = "the only door between the page and the core: plain functions and two buffers, so no generator is needed")]

use std::cell::RefCell;

use crate::Page;

thread_local! {
    static PAGE: RefCell<Page> = const { RefCell::new(Page::new()) };
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[link(wasm_import_module = "page")]
unsafe extern "C" {
    fn random(to: *mut u8, len: usize);
}

// SAFETY: getrandom declares this symbol with this signature and gives a buffer of `len` bytes it owns.
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(to: *mut u8, len: usize) -> Result<(), getrandom::Error> {
    // SAFETY: the page fills exactly the `len` bytes at `to`, inside this memory.
    unsafe { random(to, len) };
    Ok(())
}

fn with_input(f: impl FnOnce(&mut Page, &[u8]) -> crate::Answer) -> u32 {
    INPUT.with_borrow(|input| PAGE.with_borrow_mut(|page| f(page, input) as u32))
}

// SAFETY: no other symbol of the module has this name.
#[unsafe(no_mangle)]
pub extern "C" fn input(len: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|input| {
        input.resize(len, 0);
        input.as_mut_ptr()
    })
}

// SAFETY: no other symbol of the module has this name.
#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    PAGE.with_borrow(|page| page.out().as_ptr())
}

// SAFETY: no other symbol of the module has this name.
#[unsafe(no_mangle)]
pub extern "C" fn output_len() -> usize {
    PAGE.with_borrow(|page| page.out().len())
}

// SAFETY: no other symbol of the module has this name.
#[unsafe(no_mangle)]
pub extern "C" fn open_link() -> u32 {
    with_input(Page::open_link)
}

// SAFETY: no other symbol of the module has this name.
#[unsafe(no_mangle)]
pub extern "C" fn claim() -> u32 {
    with_input(Page::claim)
}

// SAFETY: no other symbol of the module has this name.
#[unsafe(no_mangle)]
pub extern "C" fn manifest() -> u32 {
    with_input(Page::manifest)
}

// SAFETY: no other symbol of the module has this name.
#[unsafe(no_mangle)]
pub extern "C" fn chunk(index: u32) -> u32 {
    with_input(|page, input| page.chunk(index, input))
}
