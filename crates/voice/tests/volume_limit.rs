//! In a process of its own: the limit is one for the whole program.

#[test]
fn the_volume_limit_stays_between_twice_and_ten_times() {
    assert_eq!(voice::volume_limit(), 200, "Discord's own");
    for (asked, given) in [(500, 500), (0, 200), (u16::MAX, 1000), (200, 200)] {
        voice::set_volume_limit(asked);
        assert_eq!(voice::volume_limit(), given);
    }
}
