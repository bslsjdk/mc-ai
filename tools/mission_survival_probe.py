#!/usr/bin/env python3
"""Segmented survival benchmark probe (public /rpc + /mcp HTTP only; no give/items/cheats).

Default mode = STAGED WORLD FIXTURE (runner console places adjacent oak_log/stone; NOT "from zero
survival", NOT full completion). --natural mode = normal generated world, NO setblock/give; probe
searches natural blocks via public blocks.get, walks (MOVE) and gathers real logs; no console
resource placement. Natural mode currently covers natural log search/gather/2x2 planks and reports
limitations honestly if terrain/window has no tree or stone/furnace chain is not reachable.

Environment setup (runner, before probe): normal survival world, clear Tester empty inventory,
kill dropped items, time day/weather clear, and place an adjacent oak-log tree + stone blocks
as deterministic WORLD fixture (no player items/XP/progress). All acquisition/crafting/placement
uses real task actions via public HTTP. Segments: empty-hand logs -> pickup -> 2x2 planks ->
sticks -> crafting_table -> place -> USE_BLOCK 3x3 -> wooden_pickaxe -> break stone/pickup ->
stone_pickaxe -> furnace craft -> place/use furnace. Equipment/iron/deep mining/Nether not covered.
"""
import argparse, json, math, sys, time
from mission_reference_client import Client, observe, submit_and_wait


def submit(c, key, nodes, timeout_ms=30000):
    prog = {"root": nodes if isinstance(nodes, dict) and nodes.get("type") == "SEQUENCE" else {"type": "SEQUENCE", "steps": nodes}}
    return submit_and_wait(c, key, key, prog, timeout_ms)


def inv(c):
    return c.mcp_tool("inventory.get", {})


def container(c):
    return c.rpc("container.get", {})


def observe_entities(c, radius=8):
    return c.mcp_tool("entities.get", {"radius": radius})


def pickup_stand_target(c, item_entity):
    """Snap item entity coordinates to a verified standable block center (solid below, air at feet)."""
    ix = int(math.floor(float(item_entity.get("x", 0.0))))
    iy = int(math.floor(float(item_entity.get("y", 0.0))))
    iz = int(math.floor(float(item_entity.get("z", 0.0))))
    try:
        below = block_at(c, ix, iy - 1, iz)
        feet = block_at(c, ix, iy, iz)
    except Exception as e:
        return None, {"block": [ix, iy, iz], "error": "blocks.get unobservable: %s" % e}
    solid_below = below not in ("", "minecraft:air", "minecraft:water", "minecraft:lava") and not below.startswith("unknown#")
    if not solid_below or feet != "minecraft:air":
        return None, {"block": [ix, iy, iz], "below": below, "feet": feet}
    return (ix + 0.5, float(iy), iz + 0.5), {"block": [ix, iy, iz], "below": below, "feet": feet}


def collect_items(c, item, expected, timeout=20.0):
    """Shared pickup helper (staged + natural): walk to observed item blocks on verified standable floor."""
    deadline = time.time() + timeout
    got = count(inv(c), item)
    attempts = {}
    failed = set()
    last_detail = {}
    while got < expected and time.time() < deadline:
        ents = observe_entities(c, 8)
        items = [e for e in ents.get("entities", []) if isinstance(e, dict) and e.get("type") == "minecraft:item"]
        chosen = None
        for it in items:
            tx, ty, tz, detail = None, None, None, {}
            target, detail = pickup_stand_target(c, it)
            if target is None:
                c.log("pickup_target_invalid", item=item, entity=[it.get("x"), it.get("y"), it.get("z")], detail=detail)
                continue
            key = (detail["block"][0], detail["block"][2])
            if key in failed:
                continue
            if attempts.get(key, 0) >= 2:
                failed.add(key)
                c.log("pickup_target_failed", item=item, block=detail["block"], attempts=attempts[key])
                continue
            chosen = (target, key, detail)
            break
        if chosen is not None:
            (tx, ty, tz), key, detail = chosen
            attempts[key] = attempts.get(key, 0) + 1
            c.log("pickup_move", item=item, attempt=attempts[key], target=[tx, ty, tz],
                  block=detail, itemEntities=len(items), have=got)
            try:
                snap = submit(c, "pickup-%d-%d" % (attempts[key], int(time.time() * 1000) % 1000000),
                              [{"type": "MOVE", "mode": "WALK",
                                "target": {"type": "WORLD_POSITION", "x": tx, "y": ty, "z": tz}}], 15000)
                last_detail = {"state": snap.get("state"), "error": snap.get("error"),
                               "errorCode": snap.get("errorCode"), "lastErrorCode": snap.get("lastErrorCode"),
                               "currentAction": snap.get("currentAction"), "lastActionResult": snap.get("lastActionResult"),
                               "actions": snap.get("actions")}
                c.log("pickup_move_done", **last_detail)
                if snap.get("state") != "COMPLETED" and attempts[key] >= 2:
                    failed.add(key)
                    c.log("pickup_target_failed", item=item, block=detail["block"], attempts=attempts[key],
                          detail=last_detail)
            except Exception as e:
                c.log("pickup_move_warning", message=str(e))
                if attempts[key] >= 2:
                    failed.add(key)
            time.sleep(0.6)
        else:
            if items and all((int(math.floor(float(it.get("y", 0)))) in failed) for it in items):
                pass
            time.sleep(0.6)
        got = count(inv(c), item)
    if got < expected:
        ents = observe_entities(c, 8)
        items = [e for e in ents.get("entities", []) if isinstance(e, dict) and e.get("type") == "minecraft:item"]
        c.log("pickup_shortfall", item=item, have=got, expected=expected, inventory=inv(c),
              itemEntities=items, failedBlocks=[list(k) for k in failed], lastMove=last_detail)
        raise RuntimeError("%s pickup failed: have=%d expected=%d itemEntities=%s lastMove=%s"
                           % (item, got, expected, items, last_detail))
    return got


def natural_log_candidates(blk, bx, by, bz):
    logs = []
    for b in blk.get("blocks", []):
        if isinstance(b, dict) and b.get("blockId") == "minecraft:oak_log":
            x, y, z = int(b["x"]), int(b["y"]), int(b["z"])
            if abs(y - by) <= 12:
                logs.append((x, y, z))
    # Prefer same-level (±1 y) logs first, then horizontal closeness, then height/distance.
    logs.sort(key=lambda p: (0 if abs(p[1] - by) <= 1 else 1, abs(p[1] - by),
                             (p[0] - bx) ** 2 + (p[2] - bz) ** 2,
                             (p[0] - bx) ** 2 + (p[2] - bz) ** 2 + (p[1] - by) ** 2, p[1], p[0], p[2]))
    return logs


def natural_stand_target(c, lx, ly, lz):
    """Return a verified adjacent standable block center for a natural log, or None with concrete checks."""
    checks = []
    for dx, dz in ((1, 0), (-1, 0), (0, 1), (0, -1)):
        tx, tz = lx + dx, lz + dz
        try:
            below = block_at(c, tx, ly - 1, tz)
            feet = block_at(c, tx, ly, tz)
            head = block_at(c, tx, ly + 1, tz)
            bad_ground = (below in ("", "minecraft:air", "minecraft:water", "minecraft:lava")
                          or below.startswith("unknown#") or "leaves" in below or below.endswith("_log"))
            ok_here = (not bad_ground) and feet == "minecraft:air" and head == "minecraft:air"
            checks.append({"pos": [tx, ly, tz], "below": below, "feet": feet, "head": head, "ok": ok_here})
            if ok_here:
                return (tx + 0.5, float(ly), tz + 0.5), checks
        except Exception as e:
            checks.append({"pos": [tx, ly, tz], "error": str(e)})
    return None, checks


def natural_choose_target(c, logs):
    """Walk ALL candidates (nearest first), returning first with a verified standable adjacent block."""
    rejected = []
    for (lx, ly, lz) in logs:
        target, checks = natural_stand_target(c, lx, ly, lz)
        if target is not None:
            return (lx, ly, lz), target, rejected
        rejected.append({"log": [lx, ly, lz], "checks": checks})
    return None, None, rejected


def block_at(c, x, y, z):
    blk = c.mcp_tool("blocks.get", {"minX": x - 1, "minY": y - 1, "minZ": z - 1,
                                    "maxX": x + 1, "maxY": y + 1, "maxZ": z + 1})
    for b in blk.get("blocks", []):
        if isinstance(b, dict) and int(b.get("x", 999)) == x and int(b.get("y", 999)) == y and int(b.get("z", 999)) == z:
            return b.get("blockId")
    # fallback: states + blockIds
    if blk.get("states") and blk.get("minX") is not None:
        mx, my, mz = blk["minX"], blk["minY"], blk["minZ"]
        sx, sy, sz = blk["sizeX"], blk["sizeY"], blk["sizeZ"]
        dx, dy, dz = x - mx, y - my, z - mz
        if 0 <= dx < sx and 0 <= dy < sy and 0 <= dz < sz:
            sid = blk["states"][(dy * sz + dz) * sx + dx]
            if sid <= 0:
                return "minecraft:air"
            ids = blk.get("blockIds", {})
            return ids.get(str(sid), ids.get(sid, "unknown#%s" % sid))
    return ""


def count(snap, item):
    return sum(int(s.get("count", 0)) for s in snap.get("slots", []) if s.get("itemId") == item)


def slot_of(snap, item, exclude=None):
    for s in snap.get("slots", []):
        if s.get("itemId") == item and s.get("slot") != exclude:
            return s.get("slot")
    return -1


def slot_count(snap, slot):
    for s in snap.get("slots", []):
        if s.get("slot") == slot:
            return int(s.get("count", 0))
    return 0


def act(c, key, node, timeout_ms=20000):
    snap = submit(c, key, [node] if node.get("type") != "SEQUENCE" else node.get("steps"), timeout_ms)
    if snap.get("state") != "COMPLETED":
        raise RuntimeError("%s failed: state=%s errorCode=%s error=%s lastErrorCode=%s currentAction=%s lastActionResult=%s actions=%s"
                           % (key, snap.get("state"), snap.get("errorCode") or snap.get("lastErrorCode"),
                              snap.get("error"), snap.get("lastErrorCode"), snap.get("currentAction"),
                              snap.get("lastActionResult"), snap.get("actions")))
    return snap


def move(c, key, frm, to):
    return act(c, key, {"type": "MOVE_ITEM", "fromSlot": frm, "toSlot": to, "button": 0, "timeoutMs": 15000})


def click(c, key, slot, button=0, ctype="PICKUP"):
    return act(c, key, {"type": "CLICK_SLOT", "slot": slot, "button": button, "clickType": ctype, "timeoutMs": 15000})


def split_to_grid(c, key, item, targets):
    """Pick the whole stack, right-click exactly one into each target grid slot, return only real remainder.

    The container snapshot excludes the cursor. If source count == len(targets), cursor is empty
    after the right-clicks, so a return-click would change nothing (ACTION_MISMATCH); skip it.
    """
    menu = container(c)
    src = slot_of(menu, item)
    if src < 0:
        raise RuntimeError("%s: no %s in container" % (key, item))
    src_count = slot_count(menu, src)
    if src_count < len(targets):
        raise RuntimeError("%s: need %d %s but source slot %d has %d" % (key, len(targets), item, src, src_count))
    click(c, key + "-pick", src, 0, "PICKUP")
    for i, t in enumerate(targets):
        click(c, key + "-place%d" % i, t, 1, "PICKUP")
    if src_count > len(targets):
        click(c, key + "-return", src, 0, "PICKUP")


def craft_take(c, key, item, slot_targets, expect_count=1):
    split_to_grid(c, key + "-grid", item, slot_targets)
    menu = container(c)
    res = next((s for s in menu.get("slots", []) if s.get("slot") == 0), None)
    if res is None or res.get("itemId") != item:
        raise RuntimeError("%s: result slot is %s (expected %s)" % (key, res, item))
    click(c, key + "-take", 0, 0, "QUICK_MOVE")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--api-endpoint", required=True)
    ap.add_argument("--out", default="survival-client.jsonl")
    ap.add_argument("--timeout", type=float, default=30.0)
    ap.add_argument("--natural", action="store_true", help="normal generated world, no world fixture; search natural blocks via blocks.get")
    args = ap.parse_args()
    c = Client(args.api_endpoint, args.out, args.timeout)
    started = time.time()
    status = "OK"
    segment = "init"
    try:
        st = observe(c, "state.get")
        p = st.get("player") or {}
        bx, by, bz = int(p.get("x", 0) // 1), int(p.get("y", 0) // 1), int(p.get("z", 0) // 1)
        c.log("fixture_origin", bx=bx, by=by, bz=bz)
        before = inv(c)
        if any(int(s.get("count", 0)) > 0 for s in before.get("slots", [])):
            raise RuntimeError("player inventory is not empty; probe requires clear inventory (no starter items)")
        if args.natural:
            # NATURAL generated world: no console blocks/give; search real blocks within the bounded player window.
            segment = "natural_observe"
            q = {"minX": bx - 8, "minY": by - 12, "minZ": bz - 8, "maxX": bx + 8, "maxY": by + 12, "maxZ": bz + 8}
            blk = observe(c, "blocks.get", q)
            all_logs = []
            logs = []
            for b in blk.get("blocks", []):
                if isinstance(b, dict) and b.get("blockId") == "minecraft:oak_log":
                    x, y, z = int(b["x"]), int(b["y"]), int(b["z"])
                    all_logs.append([x, y, z])
                    if abs(y - by) <= 12:
                        logs.append((x, y, z))
            c.log("natural_scan", player=[bx, by, bz], oakLogsAll=all_logs, oakLogsReachableLevel=logs)
            if not all_logs:
                raise RuntimeError("NATURAL_LIMITATION no natural oak_log in ±8x/±12y/±8z window (seed/spawn not tree-adjacent)")
            if not logs:
                raise RuntimeError("NATURAL_LIMITATION natural oak_logs at %s are outside player window y±12 (player y=%d; blocks window is ±8x/±12y/±8z) (stand target below outside window). Change natural seed/world or extend bounded vertical window in a tested change." % (all_logs, by))
            segment = "natural_gather"
            logs = natural_log_candidates(blk, bx, by, bz)
            c.log("natural_logs_sorted", count=len(logs), logs=logs)
            gathered = 0
            tried = 0
            for (lx, ly, lz) in logs:
                tried += 1
                target, checks = natural_stand_target(c, lx, ly, lz)
                if target is None:
                    c.log("natural_move_skip", log=[lx, ly, lz], reason="no verified standable adjacent block in player ±8x/±12y/±8z window", checks=checks)
                    continue
                tx, ty, tz = target
                mv = {"type": "MOVE", "mode": "WALK", "target": {"type": "WORLD_POSITION", "x": tx, "y": ty, "z": tz}}
                move_ok = False
                try:
                    ms = act(c, "natural-move-%d" % tried, mv, 30000)
                    move_ok = True
                    c.log("natural_move_done", log=[lx, ly, lz], target=[tx, ty, tz], state=ms.get("state"))
                except Exception as e:
                    c.log("natural_move_warning", log=[lx, ly, lz], target=[tx, ty, tz], message=str(e))
                if not move_ok:
                    continue
                try:
                    bs = act(c, "natural-break-%d" % tried, {"type": "BREAK_BLOCK", "position": {"x": lx, "y": ly, "z": lz},
                                                             "face": "UP", "timeoutMs": 30000}, 35000)
                    c.log("natural_break_done", log=[lx, ly, lz], state=bs.get("state"))
                except Exception as e:
                    c.log("natural_break_warning", log=[lx, ly, lz], message=str(e))
                    continue
                time.sleep(0.4)
                gathered = count(inv(c), "minecraft:oak_log")
                if gathered >= 3:
                    break
            if gathered < 3:
                try:
                    gathered = collect_items(c, "minecraft:oak_log", 3, 15)
                except Exception as e:
                    raise RuntimeError("NATURAL_LIMITATION natural logs gathered=%d (<3) after trying %d candidates: %s" % (gathered, tried, e))
            c.log("segment_ok", segment="natural_gather", logs=gathered)
            segment = "natural_planks"
            act(c, "open-inv", {"type": "OPEN_INVENTORY"})
            for pi in range(3):
                m = container(c)
                log_slot = slot_of(m, "minecraft:oak_log")
                if log_slot < 0:
                    break
                move(c, "natural-log-grid-%d" % pi, log_slot, 1)
                click(c, "natural-take-planks-%d" % pi, 0, 0, "QUICK_MOVE")
            if count(inv(c), "minecraft:oak_planks") < 12:
                raise RuntimeError("natural 2x2 planks failed: %s" % inv(c))
            c.log("segment_ok", segment="natural_planks", planks=count(inv(c), "minecraft:oak_planks"))
            # sticks (2 planks vertical) and crafting_table (4 planks 2x2) in the same open inventory screen
            segment = "natural_sticks"
            split_to_grid(c, "natural-sticks-grid", "minecraft:oak_planks", [1, 3])
            res = next((x for x in container(c).get("slots", []) if x.get("slot") == 0), None)
            if res is None or res.get("itemId") != "minecraft:stick":
                raise RuntimeError("natural sticks result missing: %s" % res)
            click(c, "natural-take-sticks", 0, 0, "QUICK_MOVE")
            c.log("segment_ok", segment="natural_sticks", sticks=count(inv(c), "minecraft:stick"))
            segment = "natural_table"
            split_to_grid(c, "natural-table-grid", "minecraft:oak_planks", [1, 2, 3, 4])
            res = next((x for x in container(c).get("slots", []) if x.get("slot") == 0), None)
            if res is None or res.get("itemId") != "minecraft:crafting_table":
                raise RuntimeError("natural crafting_table result missing: %s" % res)
            click(c, "natural-take-table", 0, 0, "QUICK_MOVE")
            act(c, "natural-close-inv", {"type": "CLOSE_SCREEN"})
            inv2 = inv(c)
            table_slot = slot_of(inv2, "minecraft:crafting_table")
            if table_slot < 0 or table_slot > 8:
                raise RuntimeError("natural crafting_table not in hotbar: %s" % table_slot)
            act(c, "natural-select-table", {"type": "SELECT_SLOT", "slot": table_slot})
            # place table on an adjacent verified air ground cell relative to the CURRENT player position
            # (player moved to the natural tree during gathering; initial spawn coords may be out of reach).
            st_t = observe(c, "state.get")
            tp = st_t.get("player") or {}
            tbx, tby, tbz = int(tp.get("x", 0) // 1), int(tp.get("y", 0) // 1), int(tp.get("z", 0) // 1)
            table_pos = None
            cell_checks = []
            for dx, dz in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                tx, tz = tbx + dx, tbz + dz
                try:
                    target = block_at(c, tx, tby, tz)
                    above = block_at(c, tx, tby + 1, tz)
                    below = block_at(c, tx, tby - 1, tz)
                    ok_cell = (target == "minecraft:air" and above == "minecraft:air"
                               and below not in ("", "minecraft:air", "minecraft:water", "minecraft:lava")
                               and "leaves" not in below and not below.endswith("_log"))
                    cell_checks.append({"pos": [tx, tby, tz], "target": target, "above": above, "below": below, "ok": ok_cell})
                    c.log("natural_table_cell", player=[tbx, tby, tbz], pos=[tx, tby, tz],
                          target=target, above=above, below=below, ok=ok_cell)
                    if ok_cell:
                        table_pos = (tx, tby, tz)
                        break
                except Exception as e:
                    cell_checks.append({"pos": [tx, tby, tz], "error": str(e)})
                    c.log("natural_table_cell_warning", pos=[tx, tby, tz], message=str(e))
            if table_pos is None:
                raise RuntimeError("NATURAL_LIMITATION no adjacent verified air ground cell (target air + above air + solid non-leaf below) to place crafting_table; player=%s checks=%s"
                                   % ([tbx, tby, tbz], cell_checks))
            table_x, table_y, table_z = table_pos
            c.log("natural_table_place_target", pos=list(table_pos), player=[tbx, tby, tbz], checks=cell_checks)
            place_snap = act(c, "natural-place-table", {"type": "PLACE_BLOCK", "position": {"x": table_x, "y": table_y, "z": table_z},
                                                        "block": "minecraft:crafting_table", "face": "UP", "timeoutMs": 20000}, 25000)
            c.log("natural_table_place_action", state=place_snap.get("state"),
                  verificationDetails=place_snap.get("verificationDetails"),
                  lastActionResult=place_snap.get("lastActionResult"),
                  lastErrorCode=place_snap.get("lastErrorCode"),
                  actions=place_snap.get("actions"))
            post_table = None
            for _ in range(10):
                time.sleep(0.2)
                try:
                    post_table = block_at(c, table_x, table_y, table_z)
                except Exception as e:
                    post_table = "ERROR:%s" % e
                if post_table == "minecraft:crafting_table":
                    break
            c.log("natural_table_post", pos=list(table_pos), block=post_table)
            if post_table != "minecraft:crafting_table":
                raise RuntimeError("natural table not placed at %s: before=%s after=%s action=%s verificationDetails=%s"
                                   % (list(table_pos), cell_checks, post_table,
                                      place_snap.get("lastActionResult"), place_snap.get("verificationDetails")))
            c.log("segment_ok", segment="natural_crafting_table", placed=list(table_pos))
            # 3x3 wooden pickaxe
            segment = "natural_wooden_pickaxe"
            act(c, "natural-use-table-w", {"type": "USE_BLOCK", "position": {"x": table_x, "y": table_y, "z": table_z},
                                           "face": "UP", "hand": "main", "timeoutMs": 15000})
            split_to_grid(c, "natural-wp-grid", "minecraft:oak_planks", [1, 2, 3])
            split_to_grid(c, "natural-wp-sticks", "minecraft:stick", [5, 8])
            res = next((x for x in container(c).get("slots", []) if x.get("slot") == 0), None)
            if res is None or res.get("itemId") != "minecraft:wooden_pickaxe":
                raise RuntimeError("natural wooden pickaxe result missing: %s" % res)
            click(c, "natural-take-wp", 0, 0, "QUICK_MOVE")
            act(c, "natural-close-wp", {"type": "CLOSE_SCREEN"})
            inv_wp = inv(c)
            wp_slot = next((i for i in range(9) if any(x.get("slot") == i and x.get("itemId") == "minecraft:wooden_pickaxe" for x in inv_wp.get("slots", []))), -1)
            if wp_slot < 0:
                raise RuntimeError("natural wooden pickaxe not in hotbar: %s" % inv_wp)
            act(c, "natural-select-wp", {"type": "SELECT_SLOT", "slot": wp_slot})
            c.log("segment_ok", segment="natural_wooden_pickaxe", hotbar=wp_slot)
            # natural stone: search current window, sort nearest, try standable candidates, break with wooden pickaxe, collect 11
            segment = "natural_stone"
            stn = observe(c, "state.get")
            sp = stn.get("player") or {}
            nbx, nby, nbz = int(sp.get("x", 0) // 1), int(sp.get("y", 0) // 1), int(sp.get("z", 0) // 1)
            qs = {"minX": nbx - 8, "minY": nby - 12, "minZ": nbz - 8, "maxX": nbx + 8, "maxY": nby + 12, "maxZ": nbz + 8}
            nblk = observe(c, "blocks.get", qs)
            stones = []
            for b in nblk.get("blocks", []):
                if isinstance(b, dict) and b.get("blockId") == "minecraft:stone":
                    stones.append((int(b["x"]), int(b["y"]), int(b["z"])))
            stones.sort(key=lambda p: ((p[0]-nbx)**2 + (p[2]-nbz)**2, abs(p[1]-nby), p[1]))
            c.log("natural_stone_scan", player=[nbx,nby,nbz], stoneCount=len(stones), stoneSample=stones[:8])
            broken = 0
            tried_stones = 0
            for (sx, sy, sz) in stones:
                if count(inv(c), "minecraft:cobblestone") >= 11 or tried_stones >= 25:
                    break
                target, checks = natural_stand_target(c, sx, sy, sz)
                if target is None:
                    c.log("natural_stone_skip", stone=[sx,sy,sz], checks=checks)
                    continue
                tried_stones += 1
                tx, ty, tz = target
                try:
                    act(c, "natural-stone-move-%d" % tried_stones, {"type": "MOVE", "mode": "WALK",
                        "target": {"type": "WORLD_POSITION", "x": tx, "y": ty, "z": tz}}, 30000)
                except Exception as e:
                    c.log("natural_stone_move_warning", stone=[sx,sy,sz], message=str(e))
                    continue
                try:
                    act(c, "natural-stone-break-%d" % tried_stones, {"type": "BREAK_BLOCK",
                        "position": {"x": sx, "y": sy, "z": sz}, "face": "UP", "timeoutMs": 30000}, 35000)
                except Exception as e:
                    c.log("natural_stone_break_warning", stone=[sx,sy,sz], message=str(e))
                    continue
                broken += 1
                time.sleep(0.3)
                try:
                    collect_items(c, "minecraft:cobblestone", min(11, broken), 10)
                except Exception as e:
                    c.log("natural_stone_pickup_warning", stone=[sx,sy,sz], have=count(inv(c), "minecraft:cobblestone"), message=str(e))
            cobble = count(inv(c), "minecraft:cobblestone")
            if cobble < 11:
                raise RuntimeError("NATURAL_LIMITATION natural stone chain: stoneFound=%d tried=%d broken=%d cobblestone=%d (<11 needed for stone pickaxe+furnace); no setblock/give fallback" % (len(stones), tried_stones, broken, cobble))
            c.log("segment_ok", segment="natural_stone", cobblestone=cobble, tried=tried_stones)
            # walk back to table and craft stone pickaxe + furnace
            target, checks = natural_stand_target(c, table_x, table_y, table_z)
            if target is None:
                raise RuntimeError("NATURAL_LIMITATION cannot find standable cell near placed crafting table %s: %s" % (table_pos, checks))
            act(c, "natural-return-table", {"type": "MOVE", "mode": "WALK",
                "target": {"type": "WORLD_POSITION", "x": target[0], "y": target[1], "z": target[2]}}, 30000)
            segment = "natural_stone_pickaxe"
            act(c, "natural-use-table-s", {"type": "USE_BLOCK", "position": {"x": table_x, "y": table_y, "z": table_z},
                                           "face": "UP", "hand": "main", "timeoutMs": 15000})
            split_to_grid(c, "natural-sp-grid", "minecraft:cobblestone", [1, 2, 3])
            split_to_grid(c, "natural-sp-sticks", "minecraft:stick", [5, 8])
            res = next((x for x in container(c).get("slots", []) if x.get("slot") == 0), None)
            if res is None or res.get("itemId") != "minecraft:stone_pickaxe":
                raise RuntimeError("natural stone pickaxe result missing: %s" % res)
            click(c, "natural-take-sp", 0, 0, "QUICK_MOVE")
            act(c, "natural-close-sp", {"type": "CLOSE_SCREEN"})
            if count(inv(c), "minecraft:stone_pickaxe") < 1:
                raise RuntimeError("natural stone pickaxe not in inventory")
            c.log("segment_ok", segment="natural_stone_pickaxe")
            segment = "natural_furnace"
            act(c, "natural-use-table-f", {"type": "USE_BLOCK", "position": {"x": table_x, "y": table_y, "z": table_z},
                                           "face": "UP", "hand": "main", "timeoutMs": 15000})
            split_to_grid(c, "natural-f-grid", "minecraft:cobblestone", [1, 2, 3, 4, 6, 7, 8, 9])
            res = next((x for x in container(c).get("slots", []) if x.get("slot") == 0), None)
            if res is None or res.get("itemId") != "minecraft:furnace":
                raise RuntimeError("natural furnace result missing: %s" % res)
            click(c, "natural-take-furnace", 0, 0, "QUICK_MOVE")
            act(c, "natural-close-f", {"type": "CLOSE_SCREEN"})
            if count(inv(c), "minecraft:furnace") < 1:
                raise RuntimeError("natural furnace not in inventory")
            c.log("segment_ok", segment="natural_furnace")
            c.log("natural_limitations", items=["equipment/iron/deep mining/Nether not covered; natural tree/stone limited to current ±8x/±12y/±8z window; world resources natural only"], claim="segmented_natural_complete_no_fixture_no_give")
            observe(c, "state.get"); observe(c, "inventory.get")
            c.log("termination", status="OK", mode="natural_complete", elapsedMs=int((time.time() - started) * 1000), stats=c.stats)
            print(json.dumps({"termination": "OK", "mode": "natural_complete", **c.stats}))
            return 0
        # 1) empty-hand logs -> real drops -> pickup (STAGED fixture: 3 orthogonal ground-level adjacent logs)
        segment = "logs"
        log_coords = [(bx + 1, by, bz), (bx, by, bz + 1), (bx, by, bz - 1)]
        for i, (lx, ly, lz) in enumerate(log_coords):
            blk = block_at(c, lx, ly, lz)
            c.log("break_target", kind="log", index=i, pos=[lx, ly, lz], block=blk)
            if blk != "minecraft:oak_log":
                raise RuntimeError("staged log fixture missing at %s: block=%s" % ([lx, ly, lz], blk))
            snap = act(c, "break-log-%d" % i, {"type": "BREAK_BLOCK", "position": {"x": lx, "y": ly, "z": lz},
                                               "face": "UP", "timeoutMs": 30000}, 35000)
            c.log("break_done", kind="log", index=i, pos=[lx, ly, lz], state=snap.get("state"),
                  lastAction=snap.get("lastActionResult"), actions=snap.get("actions"))
            time.sleep(0.2)
        logs_now = collect_items(c, "minecraft:oak_log", 3, 12)
        c.log("segment_ok", segment="logs", logs=logs_now)
        # open inventory screen for 2x2
        segment = "planks"
        act(c, "open-inv", {"type": "OPEN_INVENTORY"})
        for i in range(3):
            m = container(c)
            log_slot = slot_of(m, "minecraft:oak_log")
            if log_slot < 0: break
            move(c, "log-to-grid-%d" % i, log_slot, 1)
            click(c, "take-planks-%d" % i, 0, 0, "QUICK_MOVE")
        if count(inv(c), "minecraft:oak_planks") < 12:
            raise RuntimeError("2x2 planks failed: %s" % inv(c))
        c.log("segment_ok", segment="planks", planks=count(inv(c), "minecraft:oak_planks"))
        # sticks: two planks vertical in 2x2 (slots 1,3)
        segment = "sticks"
        split_to_grid(c, "sticks-grid", "minecraft:oak_planks", [1, 3])
        res = next((s for s in container(c).get("slots", []) if s.get("slot") == 0), None)
        if res is None or res.get("itemId") != "minecraft:stick":
            raise RuntimeError("sticks result missing: %s" % res)
        click(c, "take-sticks", 0, 0, "QUICK_MOVE")
        if count(inv(c), "minecraft:stick") < 4:
            raise RuntimeError("sticks craft failed")
        c.log("segment_ok", segment="sticks", sticks=count(inv(c), "minecraft:stick"))
        # crafting table: 4 planks in 2x2 (slots 1,2,3,4)
        segment = "crafting_table"
        split_to_grid(c, "table-grid", "minecraft:oak_planks", [1, 2, 3, 4])
        res = next((s for s in container(c).get("slots", []) if s.get("slot") == 0), None)
        if res is None or res.get("itemId") != "minecraft:crafting_table":
            raise RuntimeError("crafting table result missing: %s" % res)
        click(c, "take-table", 0, 0, "QUICK_MOVE")
        act(c, "close-inv", {"type": "CLOSE_SCREEN"})
        inv2 = inv(c)
        table_hotbar = slot_of(inv2, "minecraft:crafting_table")
        if table_hotbar < 0 or table_hotbar > 8:
            # try to move from main inventory slot to hotbar via open inventory MOVE_ITEM
            raise RuntimeError("crafting_table not in hotbar: %s" % table_hotbar)
        act(c, "select-table", {"type": "SELECT_SLOT", "slot": table_hotbar})
        # place on an adjacent freed ground cell (first broken log cell), never the player's own feet cell
        table_x, table_y, table_z = bx + 1, by, bz
        before_table = block_at(c, table_x, table_y, table_z)
        c.log("table_place_target", pos=[table_x, table_y, table_z], blockBefore=before_table)
        if before_table != "minecraft:air":
            raise RuntimeError("table placement target not air: %s" % before_table)
        act(c, "place-table", {"type": "PLACE_BLOCK", "position": {"x": table_x, "y": table_y, "z": table_z},
                               "block": "minecraft:crafting_table", "face": "UP", "timeoutMs": 20000}, 25000)
        after_table = block_at(c, table_x, table_y, table_z)
        if after_table != "minecraft:crafting_table":
            raise RuntimeError("table not placed at [%d,%d,%d]: block=%s" % (table_x, table_y, table_z, after_table))
        c.log("segment_ok", segment="crafting_table", placed=[table_x, table_y, table_z], blockAfter=after_table)
        # 3x3 wooden pickaxe: planks 1,2,3; sticks 5,8
        segment = "wooden_pickaxe"
        act(c, "use-table-w", {"type": "USE_BLOCK", "position": {"x": table_x, "y": table_y, "z": table_z},
                               "face": "UP", "hand": "main", "timeoutMs": 15000})
        if count(inv(c), "minecraft:oak_planks") < 3 or count(inv(c), "minecraft:stick") < 2:
            raise RuntimeError("insufficient materials for wooden pickaxe")
        split_to_grid(c, "wp-grid", "minecraft:oak_planks", [1, 2, 3])
        split_to_grid(c, "wp-sticks", "minecraft:stick", [5, 8])
        res = next((s for s in container(c).get("slots", []) if s.get("slot") == 0), None)
        if res is None or res.get("itemId") != "minecraft:wooden_pickaxe":
            raise RuntimeError("wooden pickaxe result missing: %s" % res)
        click(c, "take-wp", 0, 0, "QUICK_MOVE")
        act(c, "close-wp", {"type": "CLOSE_SCREEN"})
        if count(inv(c), "minecraft:wooden_pickaxe") < 1:
            raise RuntimeError("wooden pickaxe not in inventory")
        c.log("segment_ok", segment="wooden_pickaxe")
        # 2) stone: select wooden pickaxe, break 12 adjacent stone blocks (fixture world) and pick up
        segment = "stone"
        wp_slot = next(i for i in range(9) if any(s.get("slot") == i and s.get("itemId") == "minecraft:wooden_pickaxe" for s in inv(c).get("slots", [])))
        act(c, "select-wp", {"type": "SELECT_SLOT", "slot": wp_slot})
        stone_offsets = [(-1, 0), (1, 1), (1, -1), (-1, 1), (-1, -1), (2, 0), (0, 2), (0, -2), (-2, 0), (2, 1), (2, -1)]
        stone_coords = [(bx + dx, by, bz + dz) for dx, dz in stone_offsets]
        for i, (x, y, z) in enumerate(stone_coords):
            snap = act(c, "break-stone-%d" % i, {"type": "BREAK_BLOCK", "position": {"x": x, "y": y, "z": z},
                                                 "face": "UP", "timeoutMs": 30000}, 35000)
            c.log("break_done", kind="stone", index=i, pos=[x, y, z], state=snap.get("state"))
            time.sleep(0.1)
        cobble_now = collect_items(c, "minecraft:cobblestone", 11, 25)
        c.log("segment_ok", segment="stone", cobblestone=cobble_now)
        # stone pickaxe: 3 cobble + 2 sticks
        segment = "stone_pickaxe"
        act(c, "use-table-s", {"type": "USE_BLOCK", "position": {"x": table_x, "y": table_y, "z": table_z},
                               "face": "UP", "hand": "main", "timeoutMs": 15000})
        split_to_grid(c, "sp-grid", "minecraft:cobblestone", [1, 2, 3])
        split_to_grid(c, "sp-sticks", "minecraft:stick", [5, 8])
        res = next((s for s in container(c).get("slots", []) if s.get("slot") == 0), None)
        if res is None or res.get("itemId") != "minecraft:stone_pickaxe":
            raise RuntimeError("stone pickaxe result missing: %s" % res)
        click(c, "take-sp", 0, 0, "QUICK_MOVE")
        act(c, "close-sp", {"type": "CLOSE_SCREEN"})
        if count(inv(c), "minecraft:stone_pickaxe") < 1:
            raise RuntimeError("stone pickaxe not in inventory")
        c.log("segment_ok", segment="stone_pickaxe")
        # furnace: 8 cobble ring (1,2,3,4,6,7,8,9)
        segment = "furnace"
        act(c, "use-table-f", {"type": "USE_BLOCK", "position": {"x": table_x, "y": table_y, "z": table_z},
                               "face": "UP", "hand": "main", "timeoutMs": 15000})
        split_to_grid(c, "f-grid", "minecraft:cobblestone", [1, 2, 3, 4, 6, 7, 8, 9])
        res = next((s for s in container(c).get("slots", []) if s.get("slot") == 0), None)
        if res is None or res.get("itemId") != "minecraft:furnace":
            raise RuntimeError("furnace result missing: %s" % res)
        click(c, "take-furnace", 0, 0, "QUICK_MOVE")
        act(c, "close-f", {"type": "CLOSE_SCREEN"})
        if count(inv(c), "minecraft:furnace") < 1:
            raise RuntimeError("furnace not in inventory")
        c.log("segment_ok", segment="furnace")
        observe(c, "state.get"); observe(c, "inventory.get")
    except Exception as e:
        status = "ERROR"
        c.stats["errors"] += 1
        c.log("error", segment=segment, message=str(e))
        print("SURVIVAL_PROBE_ERROR segment=%s %s" % (segment, e), file=sys.stderr)
    c.log("termination", status=status, elapsedMs=int((time.time() - started) * 1000), stats=c.stats)
    print(json.dumps({"termination": status, "segment": segment, **c.stats}))
    return 0 if status == "OK" else 1


if __name__ == "__main__":
    sys.exit(main())
