import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, sys
from mcagent.tools.rcon import Rcon
from mcagent.bot import Bot


def log(*a):
    print(*a, flush=True)


async def m():
    r = Rcon(HOST, RCON_PORT, RCON_PASSWORD).connect()
    bot = Bot(HOST, GAME_PORT, 'ActBot')
    await bot.connect()
    await bot.start()
    await asyncio.sleep(2.0)
    x, y, z = (int(v) for v in bot.player.position)
    bx, bz = x + 1, z
    log('setblock ->', repr(r.command(f'setblock {bx} {y} {bz} minecraft:chest')))
    log('summon ->', repr(r.command(f'summon minecraft:cow {bx} {y + 1} {bz}')))
    await asyncio.sleep(0.8)

    log('plain block', await bot.player.query_block_nbt({'x': x - 2, 'y': y, 'z': z}))
    res = await bot.player.query_block_nbt({'x': bx, 'y': y, 'z': bz})
    log('chest', res)
    # entity type names are not resolved yet (entity_types.json is missing), so
    # take whatever the server spawned that is not us
    others = [e for eid, e in bot.entities.entities.items() if eid != bot.player.entity_id]
    for e in others[:5]:
        print('entity', e.id, e.type_id, [round(v, 1) for v in e.position], flush=True)
    if others:
        print('entity nbt', await bot.player.query_entity_nbt(others[0].id), flush=True)
    else:
        print('no other entities visible', flush=True)
    log('errors', bot.errors[:3], bot.player.errors[:3])
    log('stats', bot.conn.stats)
    await bot.stop()

asyncio.run(m())
