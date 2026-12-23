//! The choice and the exchange of [`super::compact`], with textures that were never made.

use super::*;

/// 64 x 64, one level, RGBA8.
const KEY: [u32; 14] = [3, 0, 0, 0, 64, 0, 64, 0x10001, 28, 1, 0, 1, 0, 0];

fn shown(hosted: &Arc<Hosted>, name: Option<Name>) -> Record {
    let shape = crate::texevents::handle_shape(&KEY, 0).expect("a shape");
    Record {
        range: Range {
            kind: Kind::Whole,
            texinfo: 0,
            class: 0,
            desc: KEY,
            first: 0,
            size: shape.layout().size,
            cpu_read: false,
            shifted: false,
            content: None,
        },
        key: KEY,
        shown: Some((0, shape, hosted.clone())),
        shown_name: name,
        shown_whole: true,
        shown_hashes: None,
        target: 0,
        changes: VecDeque::new(),
        next_change: 0,
        cpu_slices: BTreeMap::new(),
        cpu_image: None,
        loaded: None,
    }
}

fn loaded(objects: u32, sent: bool) -> Option<Box<Loading>> {
    Some(Box::new(Loading { field: true, told: true, objects, row_prefix: None, unsent: None, sent, moved_from: None }))
}

fn name(index: u32) -> Name {
    Name { path: 1, index, first: 0 }
}

/// The store has `hosted` under `name`, with `users`.
fn stored(m: &mut Mips, name: Name, hosted: &Arc<Hosted>, users: u32) {
    m.store.by_name.insert(name, Stored { hosted: hosted.clone(), key: KEY, users, since: 0, bytes: 0, hashes: None });
}

fn handles(m: &Mips, sparse: &[u64]) -> Vec<Vec<u64>> {
    movables(m, sparse).into_iter().map(|g| g.handles).collect()
}

#[test]
fn only_settled_textures_of_the_sparse_heaps_move_the_emptiest_heap_first() {
    let mut m = Mips::default();
    let a = insert(&mut m, shown(&Hosted::for_test(20, true), None));
    let b = insert(&mut m, shown(&Hosted::for_test(10, true), None));
    insert(&mut m, shown(&Hosted::for_test(30, true), None)); // Another heap.
    insert(&mut m, shown(&Hosted::for_test(0, true), None)); // None that may move.
    insert(&mut m, shown(&Hosted::for_test(10, false), None)); // Its copies are on their way.
    assert_eq!(handles(&m, &[10, 20]), [[b], [a]]);
}

#[test]
fn a_texture_with_a_user_that_does_not_show_it_stays() {
    let mut m = Mips::default();
    let hosted = Hosted::for_test(10, true);
    let a = insert(&mut m, shown(&hosted, Some(name(1))));
    let b = insert(&mut m, shown(&hosted, Some(name(1))));
    stored(&mut m, name(1), &hosted, 3);
    assert!(handles(&m, &[10]).is_empty());
    stored(&mut m, name(1), &hosted, 2);
    assert_eq!(handles(&m, &[10]), [[a, b]]);
    // An open change of one of them would copy from the texture it shows.
    let r = record(&mut m, b).ok().expect("a record");
    r.next_change = 1;
    r.changes.push_back(Change {
        id: 0,
        first: 0,
        new: (0, 0),
        shape: None,
        hosted: None,
        open: 1,
        issued: false,
        done: BTreeSet::new(),
        name: None,
        found: false,
        found_hashes: None,
        hashes: Hashes::new(),
    });
    assert!(handles(&m, &[10]).is_empty());
}

#[test]
fn a_loaded_texture_moves_only_with_its_upload_gone_and_no_object() {
    let mut m = Mips::default();
    for (objects, sent, moves) in [(0, true, true), (1, true, false), (0, false, false)] {
        let mut r = shown(&Hosted::for_test(10, true), None);
        r.loaded = loaded(objects, sent);
        let h = insert(&mut m, r);
        assert_eq!(handles(&m, &[10]).len(), usize::from(moves), "{objects} {sent}");
        free(&mut m, h);
    }
}

#[test]
fn every_handle_shows_the_new_texture_after_one_copy_and_a_reader_the_old_until_it_is_sent() {
    let mut m = Mips::default();
    let (old, new) = (Hosted::for_test(10, true), Hosted::for_test(20, false));
    let a = insert(&mut m, shown(&old, Some(name(1))));
    let mut r = shown(&old, Some(name(1)));
    r.loaded = loaded(0, true);
    let b = insert(&mut m, r);
    stored(&mut m, name(1), &old, 2);
    let moving = movables(&m, &[10]).pop().expect("one to move");
    let mut seen = Vec::new();
    show_moved(&mut m, &moving, new.clone(), 3, |handle, _, first, _, hosted, ops| {
        assert!(Arc::ptr_eq(&hosted, &new) && first == 0);
        seen.push((handle, ops));
    });
    assert_eq!(seen.iter().map(|s| (s.0, s.1.len())).collect::<Vec<_>>(), [(a, 1), (b, 0)]);
    let Op::Copy { from, into, subresources } = &seen[0].1[0] else { panic!("a copy") };
    assert!(Arc::ptr_eq(from, &old) && Arc::ptr_eq(into, &new));
    assert_eq!(*subresources, [(0, 0), (1, 1), (2, 2)]);
    assert!(Arc::ptr_eq(&m.store.by_name[&name(1)].hosted, &new));
    for h in [a, b] {
        assert!(Arc::ptr_eq(&record(&mut m, h).ok().unwrap().shown.as_ref().unwrap().2, &new));
    }
    let l = record(&mut m, b).ok().unwrap().loaded.as_ref().unwrap();
    assert!(Arc::ptr_eq(l.moved_from.as_ref().unwrap(), &old));
}

#[test]
fn kept_textures_of_the_sparse_heaps_leave_the_store() {
    let mut m = Mips::default();
    for (i, heap) in [(1, 10), (2, 20), (3, 10)] {
        stored(&mut m, name(i), &Hosted::for_test(heap, true), 0);
        m.store.kept.insert(u64::from(i), name(i));
    }
    m.store.drop_from(0, &[10]);
    assert_eq!(m.store.kept.values().map(|n| n.index).collect::<Vec<_>>(), [2]);
    assert_eq!(m.store.by_name.len(), 1);
}

#[test]
fn within_the_reserve_a_heap_with_a_kept_texture_is_left_alone() {
    let mut m = Mips::default();
    for (i, heap) in [(1, 10), (2, 20)] {
        stored(&mut m, name(i), &Hosted::for_test(heap, true), 0);
        m.store.kept.insert(u64::from(i), name(i));
    }
    // Shown, not kept.
    stored(&mut m, name(3), &Hosted::for_test(30, true), 1);
    let mut sparse = vec![30, 10, 40, 20];
    m.store.leave_kept(&mut sparse);
    assert_eq!(sparse, [30, 40]);
    assert_eq!(m.store.kept.len(), 2);
}

#[test]
fn packing_starts_at_the_line_the_kept_textures_are_trimmed_from() {
    use crate::cardmem::Figures;
    assert_eq!(packing(None), Packing::No);
    for budget in [5u64 << 30, 8 << 30, 10_637 << 20, 24 << 30] {
        let at = |used| Figures { budget, system: budget, used };
        let target = at(0).target();
        let line = target - at(0).reserve();
        for (used, what) in [
            (line, Packing::No),
            (line + 1, Packing::Early),
            (target, Packing::Early),
            (target + 1, Packing::Full),
            (budget, Packing::Full),
        ] {
            assert_eq!(packing(Some(at(used))), what, "{budget} {used}");
            assert_eq!(at(used).free_asked() > 0, what != Packing::No);
        }
        // A heap given back takes as much off what the trim asks for as off the free space.
        let heap = crate::texheap::BLOCK;
        assert_eq!(at(target).free_asked() - at(target - heap).free_asked(), heap);
    }
}

#[test]
fn a_pass_waits_for_a_submission_with_nothing_to_drain_but_not_for_ever() {
    // Not due, past the budget or not: whether anything waits is not asked.
    for over in [false, true] {
        assert!(!pass_now(9, 10, over, || panic!("asked before the pass is due")));
    }
    // Due: the first submission with nothing waiting, in the same frame too.
    assert!(!pass_now(10, 10, false, || true));
    assert!(pass_now(10, 10, false, || false));
    // Work at every submission: put off, then made all the same.
    let made = |over| (10..).find(|&frame| pass_now(frame, 10, over, || true));
    assert_eq!(made(false), Some(10 + PUT_OFF_FRAMES));
    // Past the budget: not put off.
    assert_eq!(made(true), Some(10));
    // No frame begins: still made as soon as nothing waits.
    assert!((0..100).all(|_| !pass_now(11, 10, false, || true)) && pass_now(11, 10, false, || false));
}

#[test]
fn the_store_looks_at_the_first_submission_of_each_frame_alone() {
    let looked = AtomicU64::new(u64::MAX);
    let looks: Vec<bool> = [0, 0, 0, 1, 1, 4, 4].into_iter().map(|frame| look_now(&looked, frame)).collect();
    assert_eq!(looks, [true, false, false, true, false, true, false]);
}
