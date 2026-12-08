import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, sys
from mcagent.bot import Bot

async def m():
    bot = Bot(HOST, GAME_PORT, 'BotOne')
    await bot.connect()
    await bot.start()
    print('entityId', bot.player.entity_id, 'mode', bot.player.game_mode_name)
    await asyncio.sleep(2.5)
    p0 = bot.player.position
    print('settled', [round(v, 3) for v in p0], 'ground', bot.player.on_ground,
          'block below', bot.world.get_block(int(p0[0]), int(p0[1]) - 1, int(p0[2])))
    print('observe keys', list(bot.observe(8).keys()))

    await bot.player.walk('forward')
    await asyncio.sleep(1.0)
    p1 = bot.player.position
    print('walk 1s ->', [round(v, 3) for v in p1], 'moved', round(abs(p1[0]-p0[0])+abs(p1[2]-p0[2]), 3))
    await bot.player.set_input(sprint=True)
    await asyncio.sleep(1.0)
    p2 = bot.player.position
    print('sprint 1s ->', [round(v, 3) for v in p2], 'moved', round(abs(p2[0]-p1[0])+abs(p2[2]-p1[2]), 3))
    await bot.player.stop()
    await asyncio.sleep(0.4)

    # dig the block we are standing next to
    target = {'x': int(p2[0]), 'y': int(p2[1]), 'z': int(p2[2]) + 1}
    print('target block', bot.world.get_block(**target))
    print('dig', await bot.player.dig(target))
    await asyncio.sleep(0.5)
    print('after dig', bot.world.get_block(**target))
    print('chat', [c['text'][:60] for c in list(bot.chat)[-4:]])
    print('ticks', bot.player.tick_count, 'sent', bot.player._sent)
    await bot.stop()
    print('stats', bot.conn.stats, 'errors', bot.errors[:4])
asyncio.run(m())
