import re,statistics as st,collections,sys
for f in sys.argv[1:]:
    d=collections.OrderedDict(); counts={}
    for l in open(f):
        m=re.search(r"full_bitz completed (.+) stage_ms=([\d.]+)",l)
        if m: d.setdefault(m.group(1),[]).append(float(m.group(2)))
        m=re.search(r"opening_part (.+) ms=([\d.]+)",l)
        if m: d.setdefault("  "+m.group(1),[]).append(float(m.group(2)))
        m=re.search(r"keccak_part (.+) ms=([\d.]+)",l)
        if m: d.setdefault("  keccak: "+m.group(1),[]).append(float(m.group(2)))
        m=re.search(r"hash_part (.+) calls=(\d+) amount=(\d+) ms=([\d.]+)",l)
        if m:
            d.setdefault("  hash: "+m.group(1),[]).append(float(m.group(4)))
            counts[m.group(1)]=(m.group(2),m.group(3))
        m=re.search(r"beep_opening total_ms=([\d.]+) fold_grind_ms=([\d.]+) batch_grind_ms=([\d.]+) query_grind_ms=([\d.]+)",l)
        if m: d.setdefault("    of which grinding",[]).append(sum(map(float,m.groups()[1:])))
        m=re.search(r"(?:synthesis_)?prove_ms=([\d.]+) (?:decode_)?verify_ms=([\d.]+)",l)
        if m: d.setdefault("TOTAL prove",[]).append(float(m.group(1))); d.setdefault("verify",[]).append(float(m.group(2)))
    print("==",f.split("/")[-1])
    tot=st.median(d["TOTAL prove"][1:])
    for k,v in d.items():
        v=v[1:] if len(v)>3 else v
        med=st.median(v)
        print(f"  {k:42s} {med:8.1f} ms  {100*med/tot:5.1f}%")
    for k,(calls,amount) in counts.items():
        print(f"  hash count: {k} calls={calls} bytes_or_tries={amount}")
