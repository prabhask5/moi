import sys, json
from testserver import *
p=phone(); c=Chat(p,"exec","look")
for line in sys.argv[1:]:
    a=c.plan(line); q=a.get("plan") or {}
    print("==",line,"\n",a.words[:300].split("{")[0]); print("error:",q.get("error"),"| partial:",q.get("partial")); print("changes:",[(x["what"],x.get("undo")) for x in q.get("changes",[])]); print("asked:",[(x["kind"],x["text"][:200],x.get("default"),x["answer"]) for x in q.get("asked",[])]); print(q.get("output","")[-1800:]); print("effects:",json.dumps(q.get("effects"))[:1500])
