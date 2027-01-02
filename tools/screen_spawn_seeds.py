import gzip, sys, struct, zlib, json, math

def rd(data, i, t):
    if t == 1: return struct.unpack_from('>b', data, i)[0], i+1
    if t == 2: return struct.unpack_from('>h', data, i)[0], i+2
    if t == 3: return struct.unpack_from('>i', data, i)[0], i+4
    if t == 4: return struct.unpack_from('>q', data, i)[0], i+8
    if t == 5: return struct.unpack_from('>f', data, i)[0], i+4
    if t == 6: return struct.unpack_from('>d', data, i)[0], i+8
    if t == 7: n=struct.unpack_from('>i', data, i)[0]; return data[i+4:i+4+n], i+4+n
    if t == 8: n=struct.unpack_from('>H', data, i)[0]; return data[i+2:i+2+n].decode('utf8','replace'), i+2+n
    if t == 9:
        et=data[i]; n=struct.unpack_from('>i', data, i+1)[0]; i+=5; out=[]
        for _ in range(n):
            v,i=rd(data,i,et); out.append(v)
        return out,i
    if t == 10:
        out={}
        while True:
            et=data[i]; i+=1
            if et==0: return out,i
            n=struct.unpack_from('>H', data, i)[0]; i+=2; name=data[i:i+n].decode('utf8','replace'); i+=n
            v,i=rd(data,i,et); out[name]=v
    if t == 11: n=struct.unpack_from('>i', data, i)[0]; return list(struct.unpack_from('>%di'%n, data, i+4)), i+4+4*n
    if t == 12: n=struct.unpack_from('>i', data, i)[0]; return list(struct.unpack_from('>%dq'%n, data, i+4)), i+4+8*n
    raise ValueError('tag %d'%t)

def nbt(data):
    assert data[0]==10
    n=struct.unpack_from('>H', data, 1)[0]
    v,_=rd(data, 3+n, 10); return v

def read_region(path):
    b=open(path,'rb').read(); out={}
    for idx in range(1024):
        off=(b[idx*4]<<16)|(b[idx*4+1]<<8)|b[idx*4+2]
        if off==0: continue
        pos=off*4096
        if pos+5>len(b): continue
        ln=struct.unpack_from('>I', b, pos)[0]; comp=b[pos+4]
        raw=b[pos+5:pos+4+ln]
        try: data=zlib.decompress(raw) if comp==2 else gzip.decompress(raw)
        except Exception: continue
        try: root=nbt(data)
        except Exception: continue
        cx=idx%32; cz=idx//32; out[(cx,cz)]=root
    return out

def blocks_around(world, sx, sy, sz, rx=8, ry=12, rz=8):
    blocks={}
    regions={}
    for cx in range((sx-rx)>>4, ((sx+rx)>>4)+1):
        for cz in range((sz-rz)>>4, ((sz+rz)>>4)+1):
            rp=world+'/region/r.%d.%d.mca'%(cx>>5, cz>>5)
            if rp not in regions: regions[rp]=read_region(rp)
            ch=regions[rp].get((cx&31, cz&31))
            if not ch: continue
            for sec in ch.get('sections', []):
                bsy=sec.get('Y')
                if bsy is None: continue
                bs=sec.get('block_states')
                if not bs or not bs.get('palette'): continue
                pal=[p.get('Name','') for p in bs['palette']]
                longs=bs.get('data') or []
                bits=max(4,(len(pal)-1).bit_length()) if len(pal)>1 else 4
                mask=(1<<bits)-1
                for ly in range(16):
                    y=bsy*16+ly
                    if y<sy-ry or y>sy+ry: continue
                    for lz in range(16):
                        z=cz*16+lz
                        if z<sz-rz or z>sz+rz: continue
                        for lx in range(16):
                            x=cx*16+lx
                            if x<sx-rx or x>sx+rx: continue
                            vi=(ly*256+lz*16+lx)*bits; wi=vi>>6; sh=vi&63
                            val=(longs[wi]>>sh) & mask if wi<len(longs) else 0
                            if sh+bits>64 and wi+1<len(longs): val |= (longs[wi+1] << (64-sh)) & mask
                            blocks[(x,y,z)]=pal[val] if val<len(pal) else ''
    return blocks

def eval_seed(world):
    lvl=nbt(gzip.open(world+'/level.dat','rb').read())
    d=lvl.get('Data',{})
    sx,sy,sz=d.get('SpawnX'),d.get('SpawnY'),d.get('SpawnZ')
    if sx is None: raise Exception('no spawn in level.dat')
    blocks=blocks_around(world,sx,sy,sz)
    logs=[p for p,b in blocks.items() if b=='minecraft:oak_log']
    stones=[p for p,b in blocks.items() if b=='minecraft:stone']
    stand_ok=0
    for (lx,ly,lz) in logs:
        for dx,dz in ((1,0),(-1,0),(0,1),(0,-1)):
            tx,tz=lx+dx,lz+dz
            below=blocks.get((tx,ly-1,tz),''); feet=blocks.get((tx,ly,tz),''); head=blocks.get((tx,ly+1,tz),'')
            if below and below not in ('minecraft:water','minecraft:lava') and 'leaves' not in below and not below.endswith('_log') and feet=='minecraft:air' and head=='minecraft:air':
                stand_ok+=1; break
    return {'spawn':[sx,sy,sz], 'logs':len(logs), 'standable_logs':stand_ok, 'stone':len(stones), 'log_sample':sorted(logs)[:5], 'stone_sample':sorted(stones)[:3]}
if __name__=='__main__':
    print(json.dumps(eval_seed(sys.argv[1])))
