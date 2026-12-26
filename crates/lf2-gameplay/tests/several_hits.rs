//! Several hits in the same tick push with twice their sum divided by one more than their number
//! (`0x004196F0`). The order of the two decides on the last bit of the result, and with it on whether
//! somebody who falls with a speed of exactly 1 has turned downwards already.

use lf2_gameplay::{world_average_velocities, ObjectPool};

#[test]
fn hits_of_one_tick_are_averaged_as_in_the_original() {
    let mut pool = ObjectPool::new();
    pool.exists[0] = true;
    let hit = &mut pool.slots[0];
    hit.attacks = 4;
    (hit.pic_x_gain, hit.y_accl, hit.z_accl) = (24.0, -6.0, 7.0);
    world_average_velocities(&mut pool);
    let hit = &pool.slots[0];
    let speed = [hit.x_velocity, hit.y_velocity, hit.z_velocity];
    assert_eq!(speed, [9.6, -2.4, 2.8]);
    // Two ticks of gravity later.
    assert!(hit.y_velocity + 1.7 + 1.7 >= 1.0);
}
