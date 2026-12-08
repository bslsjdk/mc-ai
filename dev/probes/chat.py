import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, sys
from mcagent.protocol.schema import load_schema
from mcagent.net.connection import Connection
from mcagent.net import login

FLAT = ('gameMode.changed',)


def flat(component):
    if isinstance(component, str):
        return component
    if not isinstance(component, dict):
        return str(component)
    out = component.get('text') or ''
    if 'translate' in component:
        out += '[translate ' + str(component['translate']) + ' ' + str(component.get('with')) + ']'
    for extra in component.get('extra') or ():
        out += flat(extra)
    return out


async def m():
    sc = load_schema('1.21.1')
    c = Connection(sc, HOST, GAME_PORT)
    await c.connect()
    await login.authenticate(c, 'ChatBot')
    await login.complete_configuration(c)
    p = await login.enter_play(c)
    print('entityId', p.data.get('entityId'))
    roots = []
    seen = []

    async def drain(seconds=2.0):
        end = asyncio.get_running_loop().time() + seconds
        while asyncio.get_running_loop().time() < end:
            try:
                q = await c.recv(timeout=0.5)
            except asyncio.TimeoutError:
                continue
            if q.name == 'keep_alive':
                await c.send('keep_alive', {'keepAliveId': int(q.data['keepAliveId'])})
            elif q.name == 'declare_commands':
                nodes = q.data['nodes']
                root = nodes[q.data.get('rootIndex', 0)]
                roots.extend(nodes[i]['children'] for i in root.get('children', []))
                names = [nodes[i].get('name') for i in roots[0] if roots]
                print('root commands:', names[:15], '... total', len(names))
            elif q.name in ('system_chat', 'player_chat'):
                text = flat(q.data.get('content') or q.data.get('plainMessage') or {})
                print('   <<', q.name, repr(text)[:180])
                seen.append(text)

    await drain(3)
    for cmd in ('say hello-unsigned', 'time add 100', 'locate structure village',
                'data get entity @s Pos', 'me waves'):
        print('-->', cmd)
        await c.send('chat_command', {'command': cmd})
        await drain(2)
    print('with slash -->', '/say hello-slash')
    await c.send('chat_command', {'command': '/say hello-slash'})
    await drain(2)
    print('closed', c.closed, c.close_reason, 'decode errors', len(c.decode_errors))

asyncio.run(m())
