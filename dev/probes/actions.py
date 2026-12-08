import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, sys
from mcagent.tools.rcon import Rcon
from mcagent.bot import Bot
from mcagent.player.inventory import ItemStack


def log(*a):
    print(*a, flush=True)


async def m():
    r = Rcon(HOST, RCON_PORT, RCON_PASSWORD).connect()
    r.command('deop ActBot')
    bot = Bot(HOST, GAME_PORT, 'ActBot')
    await bot.connect()
    await bot.start()
    await asyncio.sleep(2.0)
    x, y, z = (int(v) for v in bot.player.position)
    log('at', [x, y, z], 'mode', bot.player.game_mode_name)

    r.command('clear ActBot')
    r.command('give ActBot minecraft:dirt 8')
    r.command('give ActBot minecraft:diamond_pickaxe 1')
    r.command('give ActBot minecraft:wheat 40')
    r.command(f'setblock {x+1} {y} {z+1} minecraft:chest[facing=west]')
    for _ in range(40):
        await asyncio.sleep(0.1)
        if bot.inventory.count('wheat'):
            break
    log('hotbar', [(bot.inventory.items.name(s.item_id), s.count) for s in bot.inventory.hotbar()])

    log('--- chest: stash and take')
    chest = {'x': x + 1, 'y': y, 'z': z + 1}
    log('open', await bot.player.open_block(chest))
    win = bot.inventory.opened
    log('layout base', bot.inventory.player_base(win), 'of',
        len((bot.inventory.windows.get(win) or {}).get('slots') or {}), 'slots')
    wheat_slot = next(i for i, s in enumerate(bot.inventory.hotbar())
                      if bot.inventory.items.name(s.item_id) == 'wheat')
    log('wheat at hotbar', wheat_slot, '-> window slot',
        bot.inventory.to_window_slot(36 + wheat_slot, win))
    log('stash', await bot.player.stash(36 + wheat_slot))
    await asyncio.sleep(0.6)
    log('chest slots with items', {k: v.to_dict(bot.inventory.items)
        for k, v in (bot.inventory.windows[win]['slots'].items() if win else [])
        if not v.is_air})
    log('take back', await bot.player.take(0))
    await asyncio.sleep(0.6)
    log('wheat now', bot.inventory.count('wheat'))
    log('nbt', await bot.player.query_block_nbt(chest))
    await bot.player.close_container()
    await asyncio.sleep(0.4)
    log('opened', bot.inventory.opened, 'wheat', bot.inventory.count('wheat'))

    log('--- op commands, tab, nbt with permission')
    log(repr(r.command('op ActBot')))
    await asyncio.sleep(1.5)
    log('commands now', len(bot.player.commands), bot.player.commands[:10])
    log('tab', await bot.player.tab_complete('tim'))
    await bot.player.command('time query daytime')
    await bot.player.command('give ActBot minecraft:golden_apple 3')
    await asyncio.sleep(1.2)
    for c in list(bot.chat)[-4:]:
        log('chat', c['kind'], repr(c['text'][:70]))
    log('apples', bot.inventory.count('golden_apple'))

    log('--- eat')
    log(repr(r.command('kill ActBot'))) if False else None
    await bot.player.command('effect clear ActBot')
    idx = next((i for i, s in enumerate(bot.inventory.hotbar())
                if bot.inventory.items.name(s.item_id) == 'golden_apple'), None)
    log('golden apple slot', idx)
    if idx is not None:
        await bot.player.select_hotbar(idx)
        await bot.player.use_hand()
        await asyncio.sleep(1.6)
        log('health', bot.player.health, 'food', bot.player.food,
            'apples', bot.inventory.count('golden_apple'))

    log('--- dig placed block, then craft')
    await bot.player.select_item('dirt')
    dest = {'x': x, 'y': y, 'z': z + 3}
    await bot.player.place(dest, 'up')
    await asyncio.sleep(0.5)
    log('placed', bot.world.get_block(**dest))
    log('dig', await bot.player.dig(dest))
    log('recipes known', len(bot.recipes))

    log('--- death and respawn (flat ground)')
    log(repr(r.command('gamemode survival ActBot')))
    await asyncio.sleep(0.5)
    log('hp', bot.player.health)
    log(repr(r.command('kill ActBot')))
    for _ in range(50):
        await asyncio.sleep(0.2)
        if (bot.player.health or 0) > 0:
            break
    log('after respawn hp', bot.player.health, 'pos',
        [round(v, 2) for v in bot.player.position], 'ground', bot.player.on_ground)
    log('stats', bot.conn.stats)
    log('errors', bot.errors[:5], bot.player.errors[:5], bot.inventory.errors[:3])
    await bot.stop()

asyncio.run(m())
