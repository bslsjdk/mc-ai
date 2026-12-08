import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, sys
from mcagent.protocol.schema import load_schema
from mcagent.net.connection import Connection
from mcagent.net import login
from mcagent.tools.rcon import Rcon

R = Rcon(HOST, RCON_PORT, RCON_PASSWORD)


async def m():
    sc = load_schema('1.21.1')
    c = Connection(sc, HOST, GAME_PORT)
    await c.connect()
    await login.authenticate(c, 'InvBot')
    await login.complete_configuration(c)
    p = await login.enter_play(c)
    print('login entityId', p.data.get('entityId'))
    await asyncio.sleep(1.5)
    print(R.command('clear InvBot'))
    await asyncio.sleep(0.5)
    r = R
    for i in range(9):
        r.command(f'item replace entity InvBot hotbar.{i} with stone {i + 1}')
    for i in range(27):
        r.command(f'item replace entity InvBot container.{i} with stone {20 + i}')
    for slot, item in (('armor.feet', 'iron_boots'), ('armor.legs', 'iron_leggings'),
                       ('armor.chest', 'iron_chestplate'), ('armor.head', 'iron_helmet'),
                       ('weapon.offhand', 'diamond')):
        print(slot, '->', r.command(f'item replace entity InvBot {slot} with {item}'))
    r.command('give InvBot crafting_table 1')
    rows = []
    end = asyncio.get_running_loop().time() + 5
    while asyncio.get_running_loop().time() < end:
        try:
            q = await c.recv(timeout=1.0)
        except asyncio.TimeoutError:
            continue
        if q.name == 'keep_alive':
            await c.send('keep_alive', {'keepAliveId': int(q.data['keepAliveId'])})
        elif q.name == 'set_slot':
            rows.append((q.data.get('windowId'), q.data.get('stateId'), q.data.get('slot'), q.data.get('item')))
        elif q.name == 'held_item_slot':
            print('held_item_slot', q.data)
    seen = {}
    for w, st, slot, item in rows:
        if w != 0:
            continue
        cnt = (item or {}).get('itemCount', 0)
        if cnt == 0:
            seen.pop(slot, None)
            continue
        seen[slot] = (item.get('itemId'), cnt)
    for slot in sorted(seen):
        print(f'  container0 slot {slot:3d} -> itemId {seen[slot][0]} count {seen[slot][1]}')
    print('stateId range', min((r[1] for r in rows), default=None), max((r[1] for r in rows), default=None))
    print('nonzero windows', sorted({r[0] for r in rows}))
    print('decode errors', len(c.decode_errors), c.decode_errors[:3])
    # sanity: what are these itemIds?
    from mcagent.world.items import items
    it = items()
    for slot in sorted(seen)[:40]:
        print('   ', slot, it.name(seen[slot][0]), seen[slot][1])

asyncio.run(m())
