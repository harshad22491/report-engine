//! Memory for a single thread: small pieces come from lists by size and go back there. The search asks for
//! millions of them, and the standard allocator of WebAssembly takes a sixth of the time for that.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ptr::null_mut;

const STEP: usize = 16;
/// Pieces up to this size, in steps of 16; larger ones are left to the standard allocator.
const MOST: usize = 1024;
const LISTS: usize = MOST / STEP;
const BLOCK: usize = 1 << 16;

struct Lists {
    free: [*mut u8; LISTS],
    at: *mut u8,
    left: usize,
}
pub struct Quick(UnsafeCell<Lists>);
// SAFETY: wasm32 without atomics has one thread; it is the global allocator only there.
unsafe impl Sync for Quick {}

impl Quick {
    pub const fn new() -> Self {
        Quick(UnsafeCell::new(Lists {
            free: [null_mut(); LISTS],
            at: null_mut(),
            left: 0,
        }))
    }
}
fn list(l: &Layout) -> Option<usize> {
    (l.size() <= MOST && l.size() > 0 && l.align() <= STEP).then(|| (l.size() - 1) / STEP)
}
// SAFETY: a piece belongs to exactly one list, chosen by its layout alone, so it goes back where it came from;
// every piece is 16-aligned, at least as large as asked, and holds the pointer to the next one only while free.
unsafe impl GlobalAlloc for Quick {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let Some(i) = list(&l) else {
            return System.alloc(l);
        };
        let q = &mut *self.0.get();
        let p = q.free[i];
        if !p.is_null() {
            q.free[i] = *(p as *mut *mut u8);
            return p;
        }
        let size = (i + 1) * STEP;
        if q.left < size {
            let p = System.alloc(Layout::from_size_align_unchecked(BLOCK, STEP));
            if p.is_null() {
                return p;
            }
            (q.at, q.left) = (p, BLOCK);
        }
        let p = q.at;
        q.at = p.add(size);
        q.left -= size;
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let Some(i) = list(&l) else {
            return System.dealloc(p, l);
        };
        let q = &mut *self.0.get();
        *(p as *mut *mut u8) = q.free[i];
        q.free[i] = p;
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let new = Layout::from_size_align_unchecked(size, l.align());
        match (list(&l), list(&new)) {
            (None, None) => return System.realloc(p, l, size),
            (a, b) if a == b => return p,
            _ => {}
        }
        let to = self.alloc(new);
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(p, to, l.size().min(size));
            self.dealloc(p, l);
        }
        to
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pieces_do_not_overlap_and_keep_what_they_hold() {
        let q = Quick::new();
        let mut live: Vec<(*mut u8, Layout, u8)> = vec![];
        let mut x = 7u32;
        for n in 0..20_000u32 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let r = (x >> 8) as usize;
            // SAFETY: every pointer is used with the layout it was given for, and freed once.
            unsafe {
                if r % 5 < 2 && !live.is_empty() {
                    let (p, l, v) = live.swap_remove(r % live.len());
                    let to = 1 + (r >> 3) % 1500;
                    let p = q.realloc(p, l, to);
                    let kept = std::slice::from_raw_parts(p, to.min(l.size()));
                    assert!(kept.iter().all(|b| *b == v));
                    q.dealloc(p, Layout::from_size_align(to, l.align()).unwrap());
                } else {
                    let l = Layout::from_size_align(1 + r % 1300, 1 << (r % 5)).unwrap();
                    let p = q.alloc(l);
                    assert_eq!(p as usize % l.align(), 0);
                    p.write_bytes(n as u8, l.size());
                    live.push((p, l, n as u8));
                }
            }
        }
    }
}
