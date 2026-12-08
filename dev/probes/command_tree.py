import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, json, sys
from mcagent.protocol.schema import load_schema
from mcagent.net.connection import Connection
from mcagent.net import login


def flat(component):
    if isinstance(component, str):
        return component
    if not isinstance(component, dict):
        return str(component)
    out = component.get('text') or ''
    if 'translate' in component:
        out += '[translate %s %s]' % (component['translate'], component.get('with'))
    for extra in component.get('extra') or ():
        out += flat(extra)
    return out


async def m():
    sc = load_schema('1.21.1')
    c = Connection(sc, HOST, GAME_PORT)
    await c.connect()
    await login.authenticate(c, 'CmdBot')
    await login.complete_configuration(c)
    await login.enter_play(c)

    nodes = []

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
                nodes[:] = q.data['nodes']
                root = nodes[int(q.data.get('rootIndex', 0))]
                names = sorted(nodes[i].get('name') or '?' for i in root.get('children', []))
                print('ROOT(%d):' % len(names), names)
                print('  raw child:', json.dumps(nodes[root['children'][0]], default=str)[:400])
                for n in ('say', 'me', 'time', 'data', 'locate'):
                    if n in names:
                        i = next(j for j in nodes if nodes[j].get('name') == n)
                        print('  node', n, json.dumps(nodes[i], default=str)[:300])
            elif q.name in ('system_chat', 'player_chat'):
                print('   <<', q.name, repr(flat(q.data.get('content') or q.data.get('plainMessage') or {}))[:220])

    await drain(3)
    for cmd in ('say hello-unsigned', 'me waves', 'time add 100', 'help'):
        print('-->', cmd)
        await c.send('chat_command', {'command': cmd})
        await drain(2)
    print('closed', c.closed, c.close_reason, 'errors', len(c.decode_errors))

asyncio.run(m())
