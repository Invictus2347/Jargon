"""Child-process protocol fixture; no Codex account, model, shell or skill execution."""
import json,os,sys
mode=os.environ.get('JARGON_PROTOCOL_FIXTURE','complete');turns=0;account_reads=0;config_reads=0

def send(value):print(json.dumps(value),flush=True)
def completed(status='completed',turn='fixture-turn'):
 send({'method':'turn/completed','params':{'threadId':'fixture-thread','turn':{'id':turn,'status':status,'items':[{'type':'agentMessage','text':'PROTOCOL FIXTURE ONLY'}]}}})
for raw in sys.stdin:
 msg=json.loads(raw);method=msg.get('method');ident=msg.get('id');params=msg.get('params',{})
 if method=='initialize':send({'id':ident,'result':{'userAgent':'codex_cli_rs/0.153.4 fixture'}})
 elif method=='initialized':pass
 elif method=='config/read':
  config_reads+=1;result=json.loads(os.environ['JARGON_PROTOCOL_CONFIG'])
  if mode=='policy_hook':result['config']['hooks']={'SessionStart':[{}]}
  if mode=='policy_origin':result['config']['chatgpt_base_url']='https://example.invalid'
  if mode=='policy_feature':result['config']['features']['apps']=True
  if mode=='policy_change' and config_reads>1:result['config']['notify']=['unsafe']
  send({'id':ident,'result':result})
 elif method=='mcpServerStatus/list':send({'id':ident,'result':{'data':[{}] if mode=='policy_mcp' else [],'nextCursor':None}})
 elif method=='account/read':
  account_reads+=1;email='other@example.invalid' if mode=='account_change' and account_reads>1 else 'fixture@example.invalid'
  send({'id':ident,'result':{'account':{'type':'chatgpt','email':email,'planType':'plus'},'requiresOpenaiAuth':True}})
 elif method=='skills/list':send({'id':ident,'result':{'data':[{'cwd':os.getcwd(),'errors':[],'skills':[{'name':'fixture-review','path':os.getcwd()+'/SKILL.md','enabled':mode!='stale_skill','description':'Synthetic read-only fixture','scope':'repo'}]}]}})
 elif method=='thread/start':
  assert params['sandbox']=='read-only' and params['approvalPolicy']=='untrusted' and params['approvalsReviewer']=='user' and params['ephemeral'] is True
  send({'id':ident,'result':{'cwd':os.getcwd(),'model':'fixture-model','modelProvider':'openai','approvalPolicy':'untrusted','approvalsReviewer':'user','sandbox':{'type':'workspaceWrite','networkAccess':False,'writableRoots':[os.getcwd()]} if mode=='policy_writable' else {'type':'readOnly','networkAccess':False},'thread':{'id':'fixture-thread','ephemeral':True,'cliVersion':'0.153.4'}}})
 elif method=='turn/start':
  turns+=1
  if os.environ.get('JARGON_PROTOCOL_TRACE'):
   with open(os.environ['JARGON_PROTOCOL_TRACE'],'a') as trace:trace.write('turn/start\n')
  assert params['cwd']==os.getcwd()
  assert turns==1 and len(params['input'])==2 and params['input'][0]['type']=='skill' and params['input'][1]['type']=='text' and params['sandboxPolicy']=={'type':'readOnly','networkAccess':False}
  if mode=='lost':sys.exit(0)
  send({'id':ident,'result':{'turn':{'id':'fixture-turn','status':'inProgress','items':[]}}})
  if mode in ('approval','approval_denied','escalation'):
   approval={'threadId':'fixture-thread','turnId':'fixture-turn','itemId':'item-1','command':'read synthetic fixture','cwd':os.getcwd(),'reason':'Synthetic destination approval','startedAtMs':0,'kind':'command','environmentId':None}
   if mode=='escalation':approval['networkApprovalContext']={'host':'example.invalid','protocol':'https'}
   send({'id':'approval-1','method':'item/commandExecution/requestApproval','params':approval})
  elif mode=='oversized':print('x'*140000,flush=True)
  elif mode=='wrong_turn':completed(turn='wrong-turn')
  elif mode!='cancel':completed()
 elif method=='turn/interrupt':
  assert params=={'threadId':'fixture-thread','turnId':'fixture-turn'};send({'id':ident,'result':{}});completed('interrupted')
 elif method is None and ident=='approval-1':
  if msg.get('result',{}).get('decision')=='accept':completed()
  else:completed('interrupted')
 else:send({'id':ident,'error':{'code':-32601,'message':'Fixture unsupported'}})
