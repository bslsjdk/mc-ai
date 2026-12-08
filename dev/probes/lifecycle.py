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
    log(repr(r.command('gamerule doImmediateRespawn false')))
    log(repr(r.command('spawnpoint ActBot 8 -60 8')))
    bot = Bot(HOST, GAME_PORT, 'ActBot')
    await bot.connect()
    await bot.start()
    await asyncio.sleep(2.0)
    log('hp', bot.player.health, 'at', [round(v, 2) for v in bot.player.position],
        'ground', bot.player.on_ground, 'mode', bot.player.game_mode_name)
    log('recipes', len(bot.recipes))

    log('--- close_window round trip')
    x, y, z = (int(v) for v in bot.player.position)
    r.command(f'setblock {x+1} {y} {z} minecraft:chest[facing=west]')
    await asyncio.sleep(0.6)
    log('open', await bot.player.open_block({'x': x + 1, 'y': y, 'z': z}))
    log('opened', bot.inventory.opened)
    log('sent close', await bot.player.close_container())
    for _ in range(20):
        await asyncio.sleep(0.1)
        if bot.inventory.opened is None:
            break
    log('opened now', bot.inventory.opened,
        'close_window seen', bot.packets_seen.get('close_window'))

    log('--- death then respawn (client sends perform_respawn)')
    log(repr(r.command('damage ActBot 100 player_attack')))
    for _ in range(30):
        await asyncio.sleep(0.1)
        if (bot.player.health or 1) <= 0:
            break
    log('dead hp', bot.player.health, 'packets', {k: bot.packets_seen.get(k)
        for k in ('update_health', 'respawn', 'death_combat_event', 'game_state_change')})
    seen = dict(bot.packets_seen)
    for _ in range(80):
        await asyncio.sleep(0.25)
        if (bot.player.health or 0) > 0:
            break
    new = {k: v - seen.get(k, 0) for k, v in bot.packets_seen.items() if v != seen.get(k, 0)}
    log('alive hp', bot.player.health, 'at', [round(v, 2) for v in bot.player.position],
        'ground', bot.player.on_ground)
    log('packets after death', new)
    log('errors', bot.errors[:4], bot.player.errors[:4])
    log('stats', bot.conn.stats)
    await bot.stop()

asyncio.run(m())
