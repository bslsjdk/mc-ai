"""Physics behaviour tests -- no server needed, the world is a float plane.

These check the properties the bot actually depends on: standing still on
geometry, the terminal walk and sprint speeds, jump height, one-block step-up,
and that a wall stops us.
"""

import math

from mcagent.player.physics import (ACCEL_AIR, DRAG_AIR_XZ, DRAG_GROUND_XZ, GRAVITY,
                                    JUMP_VELOCITY, PLAYER_HEIGHT, PLAYER_WIDTH, Box, Physics)


class Plane:
    """Solid at y < floor, plus an optional raised ledge region."""

    def __init__(self, floor=0, ledge=None):
        self.floor = floor
        self.ledge = ledge or ()

    def is_solid(self, x, y, z):
        if (x, y, z) in self.ledge:
            return True
        return y < self.floor


def build(**kwargs):
    return Physics(Plane(**kwargs))


def walk(ph, start=(0.5, 0.0, 0.5), yaw=0.0, ticks=200, **inputs):
    position, velocity, on_ground = start, (0.0, 0.0, 0.0), True
    path = []
    for _ in range(ticks):
        position, velocity, on_ground = ph.tick(position, velocity, on_ground=on_ground,
                                                yaw=yaw, **inputs)
        path.append((position, velocity, on_ground))
    return path


def test_standing_still_does_not_sink():
    ph = build()
    path = walk(ph, ticks=40)
    _, _, on_ground = path[-1]
    assert on_ground
    assert abs(path[-1][0][1]) < 1e-6, path[-1][0]


def test_walk_reaches_vanilla_terminal_speed():
    ph = build()
    path = walk(ph, forward=1.0, ticks=60)
    # the velocity carried between ticks is already dragged; the distance covered
    # in a tick is the pre-drag value, which is what vanilla's 0.216 describes
    (before, _, _), (after, _, _) = path[-2], path[-1]
    stride = math.hypot(after[0] - before[0], after[2] - before[2])
    # 0.1 / (1 - 0.6 * 0.91) = 0.22 blocks/tick
    assert abs(stride - 0.22) < 0.005, stride
    assert abs(path[-1][0][2] - 0.5) > 10.0, path[-1][0]


def test_forward_at_yaw_zero_is_south_and_right_is_west():
    ph = build()
    south = walk(ph, forward=1.0, ticks=20)[-1][0]
    assert south[2] > 0.5 and abs(south[0] - 0.5) < 1e-6
    west = walk(ph, strafe=1.0, ticks=20)[-1][0]
    assert west[0] < 0.5 and abs(west[2] - 0.5) < 1e-6


def test_sprint_is_faster_than_walk():
    ph = build()
    walk_speed = math.hypot(*walk(ph, forward=1.0, ticks=60)[-1][1][0::2])
    sprint_speed = math.hypot(*walk(ph, forward=1.0, sprint=True, ticks=60)[-1][1][0::2])
    assert sprint_speed > walk_speed * 1.2


def test_jump_lifts_about_one_and_a_quarter_blocks():
    ph = build()
    position, velocity, on_ground = (0.5, 0.0, 0.5), (0.0, 0.0, 0.0), True
    position, velocity, on_ground = ph.tick(position, velocity, on_ground=on_ground, jump=True)
    apex = position[1]
    for _ in range(40):
        position, velocity, on_ground = ph.tick(position, velocity, on_ground=on_ground)
        apex = max(apex, position[1])
        if on_ground:
            break
    assert 1.1 < apex < 1.35, apex
    assert on_ground, "should land back on the floor"


def test_a_full_block_needs_a_jump():
    """Step height is 0.6, so a one-block lip is a wall until we jump it."""
    ledge = [(x, 0, z) for x in range(-2, 3) for z in range(4, 20)]
    ph = build(ledge=ledge)
    blocked = walk(ph, forward=1.0, ticks=60)
    assert max(point[0][1] for point in blocked) < 0.1, blocked[-1][0]
    assert blocked[-1][0][2] < 4.0, blocked[-1][0]

    position, velocity, on_ground = (0.5, 0.0, 0.5), (0.0, 0.0, 0.0), True
    hops = 0
    for _ in range(120):
        jump = on_ground and hops == 0 or position[2] > 3.2
        if jump:
            hops += 1
        position, velocity, on_ground = ph.tick(position, velocity, on_ground=on_ground,
                                                forward=1.0, yaw=0.0, jump=jump)
        if position[1] > 0.9 and on_ground:
            break
    assert position[1] > 0.9, position
    assert on_ground, "should be standing on top of the ledge"


def test_wall_stops_movement():
    wall = [(x, y, 6) for x in range(-4, 5) for y in range(0, 4)]
    ph = build(ledge=wall)
    path = walk(ph, forward=1.0, ticks=60)
    assert path[-1][0][2] < 6.0, path[-1][0]


def test_steps_up_onto_a_half_height_shape():
    """The step assist is what clears slabs; ``colliders`` is its shape hook."""

    class Slabs:
        def is_solid(self, x, y, z):
            return y < 0 or (y == 0 and z >= 4)

    ph = Physics(Slabs())
    plain = ph.colliders

    def colliders(area):
        out = []
        for box in plain(area):
            if box.min_y == 0.0:  # the slab row only occupies the lower half
                box = Box(box.min_x, 0.0, box.min_z, box.max_x, 0.5, box.max_z)
            out.append(box)
        return out

    ph.colliders = colliders
    path = walk(ph, forward=1.0, ticks=60)
    assert path[-1][0][1] > 0.4, path[-1][0]
    assert path[-1][2], "should be standing on the slab"


def test_air_control_is_weak():
    ph = build()
    grounded = math.hypot(*walk(ph, forward=1.0, ticks=60)[-1][1][0::2])
    # airborne at y=5 with the same southbound momentum, then try to steer harder
    position, velocity, on_ground = (0.5, 5.0, 0.5), (0.0, 0.0, grounded), False
    for _ in range(10):
        position, velocity, on_ground = ph.tick(position, velocity, on_ground=on_ground,
                                                forward=1.0, yaw=0.0)
    gained = velocity[2] - grounded
    assert 0.0 < gained < ACCEL_AIR * 12, gained


def test_drag_and_gravity_constants_match_the_docstring():
    assert abs(DRAG_GROUND_XZ - 0.546) < 1e-9
    assert DRAG_AIR_XZ == 0.98 and GRAVITY == 0.08
    assert (PLAYER_WIDTH, PLAYER_HEIGHT) == (0.6, 1.8)
