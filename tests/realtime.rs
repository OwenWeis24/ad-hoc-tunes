//! The callback-side read path must not touch the heap.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::num::NonZeroUsize;

use ad_hoc_tunes::audio::{Frame, frame_ring};

thread_local! {
    static HEAP_CALLS: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

fn count() {
    HEAP_CALLS.with(|calls| calls.set(calls.get() + 1));
}

// SAFETY: every call is forwarded unchanged to `System`; the counter is a
// const-initialised thread-local without a destructor, so it never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        count();
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn ring_never_touches_the_heap_after_setup() {
    let (mut writer, mut reader) = frame_ring(NonZeroUsize::new(512).unwrap());
    let input = [Frame::SILENCE; 300];
    let mut output = [Frame::SILENCE; 256];
    let mut padded = 0;

    let before = HEAP_CALLS.get();
    for _ in 0..1_000 {
        let _ = writer.write(&input);
        padded += reader.read_or_silence(&mut output);
        padded += reader.read_or_silence(&mut output);
    }
    let during = HEAP_CALLS.get() - before;

    assert_eq!(during, 0);
    assert!(padded > 0, "the underrun path was not exercised");
    drop(Box::new(padded));
    assert!(HEAP_CALLS.get() > before, "the counter is not working");
}
