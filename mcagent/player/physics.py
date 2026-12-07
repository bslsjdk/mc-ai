"""Player movement: AABB collision against the world model, in vanilla units.

The client is the movement authority -- the server only *accepts* position packets
and rubber-bands or kicks players whose numbers are impossible -- so this has to
behave like the real thing rather than merely being plausible.  The constants and
the resolution order follow ``LivingEntity.travel`` / ``Entity.move``:

* the player box is 0.6 x 1.8 x 0.6, centred on (x, z), feet at ``y``;
* per tick (20 tps): gravity 0.08 blocks/tick, then ``velocity.y *= 0.98``;
* horizontal drag is ``0.98`` in the air and ``0.6 * 0.91 = 0.546`` on the ground,
  which is why a released key skids rather than stopping dead;
* ground acceleration is ``0.1`` times the movement-speed ratio (a player's
  ``generic.movement_speed`` base is 0.1, confirmed live), air acceleration only
  0.02 -- mid-air control is deliberately weak;
* a jump sets ``velocity.y = 0.42``;
* collisions resolve **Y, then X, then Z** (vanilla's ``YXZ`` order), and a
  blocked horizontal move while standing gets a lift attempt of up to
  ``generic.step_height`` (0.6 blocks).

Terminal speeds fall out of accel / (1 - drag): walking
``0.1 / 0.454 = 0.22`` blocks/tick (vanilla 0.216) and sprinting
``0.13 / 0.454 = 0.286`` (vanilla 0.28).  The numbers were checked against the
server's own ``data get entity <name> Pos`` after walking, jumping and stepping up
one block; see ``docs/protocol-notes.md``.
"""

from __future__ import annotations

import math
from dataclasses import dataclass

PLAYER_WIDTH = 0.6
PLAYER_HEIGHT = 1.8
EYE_HEIGHT = 1.62
#: player generic.movement_speed base, read from a live server
PLAYER_SPEED = 0.1
GRAVITY = 0.08
DRAG_AIR_XZ = 0.98
DRAG_GROUND_XZ = 0.6 * 0.91
DRAG_Y = 0.98
ACCEL_GROUND = 0.1
ACCEL_AIR = 0.02
SPRINT_FACTOR = 1.3
SNEAK_FACTOR = 0.3
JUMP_VELOCITY = 0.42
STEP_HEIGHT = 0.6
FLY_DRAG = 0.98
FLY_ACCELERATION = 0.1
SWIM_ACCELERATION = 0.02
SWIM_GRAVITY = 0.04
WATER_DRAG_XZ = 0.8
WATER_DRAG_Y = 0.8
EPSILON = 1.0e-7


@dataclass(frozen=True)
class Box:
    """Axis-aligned box in world blocks."""

    min_x: float
    min_y: float
    min_z: float
    max_x: float
    max_y: float
    max_z: float

    @classmethod
    def at(cls, x: float, y: float, z: float, width: float = PLAYER_WIDTH,
           height: float = PLAYER_HEIGHT) -> "Box":
        half = width / 2.0
        return cls(x - half, y, z - half, x + half, y + height, z + half)

    def inflated(self, x: float, y: float, z: float) -> "Box":
        return Box(self.min_x - x, self.min_y - y, self.min_z - z,
                   self.max_x + x, self.max_y + y, self.max_z + z)

    def offset(self, dx: float = 0.0, dy: float = 0.0, dz: float = 0.0) -> "Box":
        return Box(self.min_x + dx, self.min_y + dy, self.min_z + dz,
                   self.max_x + dx, self.max_y + dy, self.max_z + dz)

    def intersects(self, other: "Box") -> bool:
        return (self.min_x < other.max_x and self.max_x > other.min_x
                and self.min_y < other.max_y and self.max_y > other.min_y
                and self.min_z < other.max_z and self.max_z > other.min_z)

    def axis(self, index: int) -> tuple[float, float]:
        return ((self.min_x, self.max_x), (self.min_y, self.max_y),
                (self.min_z, self.max_z))[index]

    def span(self, index: int, low: bool) -> float:
        return self.axis(index)[0 if low else 1]


def input_vector(yaw: float, forward: float, strafe: float) -> tuple[float, float]:
    """Direction input -> (dx, dz).

    Minecraft yaw is 0 = south (+Z) and grows toward west, so the facing vector is
    ``(-sin, cos)`` and turning right -- the positive strafe direction -- is its
    yaw derivative, ``(-cos, -sin)``.
    """
    rad = math.radians(yaw)
    sin, cos = math.sin(rad), math.cos(rad)
    return (forward * -sin + strafe * -cos, forward * cos + strafe * -sin)


def clamp_speed(vx: float, vz: float, limit: float | None) -> tuple[float, float]:
    if not limit:
        return vx, vz
    magnitude = math.hypot(vx, vz)
    if magnitude <= limit:
        return vx, vz
    scale = limit / magnitude
    return vx * scale, vz * scale


def _step_candidates(step_height: float) -> tuple[float, ...]:
    """Whole-block lifts to try, tallest first -- vanilla steps in one go."""
    return tuple(round(step_height - 0.2 * i, 3) for i in range(int(step_height / 0.2) + 1)
                 if step_height - 0.2 * i > 0)


class Physics:
    """Steps a player-shaped box through a :class:`~mcagent.world.world.World`."""

    def __init__(self, world, width: float = PLAYER_WIDTH, height: float = PLAYER_HEIGHT,
                 step_height: float = STEP_HEIGHT):
        self.world = world
        self.width = width
        self.height = height
        self.step_height = step_height
        self.jumped = False

    # -- geometry ----------------------------------------------------------
    def box(self, position) -> Box:
        x, y, z = position
        return Box.at(x, y, z, self.width, self.height)

    def colliders(self, area: Box) -> list[Box]:
        """Full-block boxes for every solid cell overlapping ``area``."""
        out = []
        world = self.world
        for x in range(math.floor(area.min_x), math.ceil(area.max_x)):
            for z in range(math.floor(area.min_z), math.ceil(area.max_z)):
                for y in range(math.floor(area.min_y), math.ceil(area.max_y)):
                    if world.is_solid(x, y, z):
                        out.append(Box(float(x), float(y), float(z),
                                       float(x + 1), float(y + 1), float(z + 1)))
        return out

    def free(self, position) -> bool:
        area = self.box(position)
        return not any(area.intersects(box) for box in self.colliders(area))

    def supported(self, x: float, y: float, z: float) -> bool:
        """True when solid geometry holds the feet up."""
        area = self.box((x, y - 0.03, z))
        for box in self.colliders(area):
            if area.intersects(box) and abs(box.max_y - (y - 0.03)) < 0.031:
                return True
        return False

    def eye(self, position) -> tuple[float, float, float]:
        return (position[0], position[1] + EYE_HEIGHT, position[2])

    # -- clipping ----------------------------------------------------------
    def clip(self, area: Box, index: int, distance: float, boxes: list[Box]) -> float:
        """Shorten ``distance`` along ``index`` to the first solid surface.

        Only boxes wholly beyond the moving face count -- vanilla's rule, and what
        keeps a player momentarily inside geometry (a block pushed into them by a
        lagged update) from being flung sideways.
        """
        if distance == 0.0:
            return 0.0
        others = [axis for axis in range(3) if axis != index]
        for other in boxes:
            first, second = other.axis(others[0]), other.axis(others[1])
            if not (first[0] < area.axis(others[0])[1] and first[1] > area.axis(others[0])[0]):
                continue
            if not (second[0] < area.axis(others[1])[1] and second[1] > area.axis(others[1])[0]):
                continue
            if distance < 0.0:
                limit = other.span(index, low=False) - area.span(index, low=True)
                if limit <= 0.0 and limit > distance:
                    distance = limit
            else:
                limit = other.span(index, low=True) - area.span(index, low=False)
                if limit >= 0.0 and limit < distance:
                    distance = limit
        return distance

    def _move_axis(self, position, velocity, index: int, boxes: list[Box]):
        clipped = self.clip(self.box(position), index, velocity[index], boxes)
        moved = list(position)
        moved[index] += clipped
        return tuple(moved), clipped

    def move(self, position, velocity) -> tuple[tuple[float, float, float],
                                                tuple[float, float, float], bool]:
        """Resolve a displacement along Y, then X, then Z, with step-up assist."""
        vx, vy, vz = velocity
        area = self.box(position).inflated(abs(vx) + 1.0, abs(vy) + 1.0, abs(vz) + 1.0)
        position, clipped_y = self._move_axis(position, (vx, vy, vz), 1, self.colliders(area))
        landed = vy < 0.0 and abs(clipped_y - vy) > EPSILON
        area = self.box(position).inflated(abs(vx) + 1.0, 0.0, abs(vz) + 1.0)
        boxes = self.colliders(area)
        moved, dx = self._move_axis(position, (vx, 0.0, vz), 0, boxes)
        moved, dz = self._move_axis(moved, (0.0, 0.0, vz), 2, boxes)
        if landed and _blocked((vx, vz), (dx, dz)):
            stepped = self._try_step(position, (vx, vz))
            if stepped is not None:
                return stepped
        return moved, (dx, clipped_y, dz), landed

    def _try_step(self, start, wanted):
        """Lift, walk, and settle -- one ``step_height`` is all vanilla grants."""
        lift = self.step_height
        raised = (start[0], start[1] + lift, start[2])
        if not self.free(raised):
            # try shorter nudges, which is what the game does on slabs and stairs
            for smaller in _step_candidates(self.step_height):
                if smaller >= lift:
                    continue
                raised = (start[0], start[1] + smaller, start[2])
                if self.free(raised):
                    lift = smaller
                    break
            else:
                return None
        area = self.box(raised).inflated(abs(wanted[0]) + 1.0, 0.0, abs(wanted[1]) + 1.0)
        boxes = self.colliders(area)
        moved, dx = self._move_axis(raised, (wanted[0], 0.0, 0.0), 0, boxes)
        moved, dz = self._move_axis(moved, (0.0, 0.0, wanted[1]), 2, boxes)
        if _blocked(wanted, (dx, dz)):
            return None
        settle = self.clip(self.box(moved), 1, -lift,
                           self.colliders(self.box(moved).inflated(0.0, 1.0, 0.0)))
        landed = (moved[0], moved[1] + settle, moved[2])
        if not self.supported(*landed):
            return None
        return landed, (dx, 0.0, dz), True

    # -- one client tick ---------------------------------------------------
    def tick(self, position, velocity, *, on_ground: bool, forward: float = 0.0,
             strafe: float = 0.0, yaw: float = 0.0, jump: bool = False,
             sneak: bool = False, sprint: bool = False, flying: bool = False,
             in_water: bool = False, speed: float = PLAYER_SPEED,
             vertical: float = 0.0) -> tuple[tuple[float, float, float],
                                             tuple[float, float, float], bool]:
        """Advance one tick and return ``(position, velocity, on_ground)``.

        ``forward``/``strafe``/``vertical`` are -1..1 inputs; ``speed`` is the
        player's ``generic.movement_speed`` base value.
        """
        vx, vy, vz = velocity
        ax, az = input_vector(yaw, forward, strafe)
        if flying:
            rate = FLY_ACCELERATION * (1.0 + abs(vertical) * 2.0)
            vx = (vx + ax * rate) * FLY_DRAG
            vz = (vz + az * rate) * FLY_DRAG
            vy = vertical * rate
            position, velocity, landed = self.move(position, (vx, vy, vz))
            return position, velocity, on_ground
        if in_water:
            vx = (vx + ax * SWIM_ACCELERATION * (speed / PLAYER_SPEED))
            vz = (vz + az * SWIM_ACCELERATION * (speed / PLAYER_SPEED))
            vy = vy - SWIM_GRAVITY + (0.06 if jump else 0.0)
            drag_x, drag_y, drag_z = WATER_DRAG_XZ, WATER_DRAG_Y, WATER_DRAG_XZ
        else:
            # gravity always applies; a grounded player simply has the resulting
            # downward step clipped away, which is what reports "landed" below
            vy -= GRAVITY
            accel = (speed / PLAYER_SPEED) * (
                ACCEL_GROUND * (SPRINT_FACTOR if sprint else 1.0) * (SNEAK_FACTOR if sneak else 1.0)
                if on_ground else ACCEL_AIR)
            vx += ax * accel
            vz += az * accel
            if on_ground and jump:
                vy = JUMP_VELOCITY
                self.jumped = True
            drag_x = drag_z = DRAG_GROUND_XZ if on_ground else DRAG_AIR_XZ
            drag_y = DRAG_Y
        # vanilla moves with the *undragged* velocity and applies drag afterwards,
        # which is why the terminal speed is accel / (1 - drag) and not smaller
        position, velocity, landed = self.move(position, (vx, vy, vz))
        vx, vy, vz = velocity[0] * drag_x, velocity[1] * drag_y, velocity[2] * drag_z
        on_ground = landed or (vy >= -EPSILON and self.supported(*position))
        return position, (vx, vy, vz), on_ground

    def settle(self, position, ticks: int = 40) -> tuple[tuple[float, float, float], bool]:
        """Drop the box onto the floor, used after a teleport."""
        velocity = (0.0, 0.0, 0.0)
        on_ground = False
        for _ in range(ticks):
            position, velocity, on_ground = self.tick(position, velocity, on_ground=on_ground)
            if on_ground:
                break
        return position, on_ground


def _blocked(wanted, got) -> bool:
    return abs(got[0]) < abs(wanted[0]) - 1e-6 or abs(got[1]) < abs(wanted[1]) - 1e-6
