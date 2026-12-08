import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, sys, time
from pathlib import Path
from collections import Counter
from mcagent.protocol.schema import load_schema
from mcagent.net.connection import Connection
from mcagent.net import login
from mcagent.world.chunk import parse_chunk_data
async def main():
    sc=load_schema('1.21.1')
    conn=Connection(sc,HOST,GAME_PORT); await conn.connect()
    await login.authenticate(conn,'QoderBot'); await login.complete_configuration(conn)
    lp=await conn.expect('login',timeout=15)
    print('play entityId',lp.data['entityId'],'world',lp.data.get('worldState'))
    seen=Counter(); chunks=[]; pos=None
    end=time.time()+8
    while time.time()<end:
        try: p=await conn.recv(timeout=0.5)
        except asyncio.TimeoutError: continue
        seen[p.name]+=1
        if p.name=='map_chunk': chunks.append(p)
        if p.name=='position': pos=p.data
    print('errors',conn.decode_errors[:5],'count',conn.stats['decode_errors'])
    print('packets',seen.most_common(8))
    tot=0
    for p in chunks:
        parse_chunk_data(p.data['chunkData'],24); tot+=1
    print('chunks',tot,'pos',{k:v for k,v in (pos or {}).items() if k in ('x','y','z')})
    # dump block palette of the chunk we stand in
    if chunks:
        import json
        blocks=json.load(open(Path(__file__).resolve().parents[2] / 'mcagent/data/pc/1.21.1/blocks.json'))
        bystate={}
        for b in blocks:
            for sid in range(b['defaultState'] and b['minStateId'], b['maxStateId']+1): bystate.setdefault(sid,b['name'])
        s=parse_chunk_data(chunks[0].data['chunkData'],24)
        c=Counter()
        for sec in s:
            if sec.blocks.kind=='single': c[sec.blocks.value]+=4096
            else:
                for v in sec.blocks.values(4096): c[v]+=1
        print('top states', [(bystates.get(k,'?') if False else bystate.get(k,str(k)),v) for k,v in c.most_common(6)])
    await conn.close()
asyncio.run(main())
