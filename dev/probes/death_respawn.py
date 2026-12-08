import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, sys, time
from mcagent.tools.rcon import Rcon
from mcagent.bot import Bot


def log(*a):
    print(*a, flush=True)


async def m():
    r = Rcon(HOST, RCON_PORT, RCON_PASSWORD).connect()
    bot = Bot(HOST, GAME_PORT, 'ActBot')
    marks = []
    bot.on("death", lambda d: marks.append(("death", round(time.monotonic(), 2))))
    bot.on("respawning", lambda d: marks.append(("respawning", round(time.monotonic(), 2))))
    bot.on("respawn", lambda d: marks.append(("respawn", round(time.monotonic(), 2))))
    await bot.connect()
    await bot.start()
    await asyncio.sleep(2.0)
    log('start hp', bot.player.health, 'pos', [round(v, 1) for v in bot.player.position])
    t0 = time.monotonic()
    for t in marks:
        t[1] = round(t[1] - t0, 2)
    log('diff ->', repr(r.command('difficulty hard')))
    log('damage ->', repr(r.command('damage ActBot 100 generic_kill')))
    low = None
    for _ in range(200):
        await asyncio.sleep(0.05)
        h = bot.player.health
        if h is not None and h <= 0 and low is None:
            low = round(time.monotonic() - t0, 2)
        if h is not None and h > 0 and low is not None:
            break
    log('saw dead at', low, 'events', marks)
    log('after hp', bot.player.health, 'pos', [round(v, 1) for v in bot.player.position],
        'food', bot.player.food, 'mode', bot.player.game_mode_name)
    log('errors', bot.errors[:3], bot.player.errors[:3])
    log('stats', bot.conn.stats)
    await bot.stop()

asyncio.run(m())
