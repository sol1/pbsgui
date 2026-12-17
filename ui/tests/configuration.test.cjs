const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
function page(handler=async()=>({}),role='admin'){
 const elements=new Map(),handlers={},calls=[],downloads=[],blobs=[];
 const element=()=>({value:'',checked:false,disabled:false,files:[],listeners:{},classList:{toggle(){}},append(){},replaceChildren(){},addEventListener(name,callback){this.listeners[name]=callback;},click(){downloads.push({href:this.href,name:this.download});}});
 const el=id=>{if(!elements.has(id))elements.set(id,element());return elements.get(id);};
 const context={Blob,URL:{createObjectURL(blob){blobs.push(blob);return 'blob:fixture';},revokeObjectURL(){}},window:{addEventListener(name,callback){handlers[name]=callback;},pbsgui:{user:{username:'fixture',role},ready:Promise.resolve(),invoke:async(name,args)=>{calls.push({name,args});return handler(name,args);}}},document:{getElementById:el,createElement:element}};
 vm.runInNewContext(fs.readFileSync(require.resolve('../configuration.js'),'utf8'),context);handlers.DOMContentLoaded();
 return {context,el,calls,downloads,blobs};
}
const submit={preventDefault(){}};
test('configuration download exports encrypted bytes and clears recovery password fields',async()=>{
 const p=page(async()=>({data:'encrypted-fixture',filename:'configuration.pbsgui'}));
 p.el('configuration-password').value='fixture password';p.el('configuration-confirm').value='fixture password';
 await p.el('configuration-export').onsubmit(submit);
 assert.equal(p.calls[0].name,'backup_configuration');assert.equal(await p.blobs[0].text(),'encrypted-fixture');assert.equal(p.downloads[0].name,'configuration.pbsgui');assert.equal(p.el('configuration-password').value,'');assert.equal(p.el('configuration-confirm').value,'');
});
test('mismatched passwords and non-admins cannot request a configuration backup',async()=>{
 for(const role of ['config','read_only','admin']){
  const p=page(undefined,role);p.el('configuration-password').value='fixture password';p.el('configuration-confirm').value='different password';await p.el('configuration-export').onsubmit(submit);assert.equal(p.calls.length,0);assert.equal(p.downloads.length,0);
 }
});
test('a changed sign-in cannot receive a late configuration download',async()=>{
 let resolve;const p=page(()=>new Promise(done=>{resolve=done;}));p.el('configuration-password').value='fixture password';p.el('configuration-confirm').value='fixture password';
 const request=p.el('configuration-export').onsubmit(submit);p.context.window.pbsgui.user={username:'other',role:'read_only'};resolve({data:'encrypted',filename:'backup.pbsgui'});await request;assert.equal(p.downloads.length,0);
});
test('configuration restore requires a preview, confirmation and unchanged password',async()=>{
 const p=page(async name=>name==='inspect_configuration_backup'?{files:4,credentials:3}:'staged');p.el('configuration-file').files=[{size:10,text:async()=>'encrypted'}];p.el('configuration-restore-password').value='fixture password';
 await p.el('configuration-restore').onclick();assert.equal(p.calls.length,0);
 await p.el('configuration-import').onsubmit(submit);assert.equal(p.el('configuration-restore').disabled,true);
 p.el('configuration-restore-confirm').checked=true;p.el('configuration-restore-confirm').onchange();assert.equal(p.el('configuration-restore').disabled,false);
 p.el('configuration-restore-password').listeners.input();assert.equal(p.el('configuration-restore').disabled,true);
 await p.el('configuration-import').onsubmit(submit);p.el('configuration-restore-confirm').checked=true;p.el('configuration-restore-confirm').onchange();await p.el('configuration-restore').onclick();
 const request=p.calls.find(c=>c.name==='restore_configuration');assert.equal(request.args.confirmed,true);assert.equal(request.args.resumeSchedules,false);assert.equal(p.el('configuration-restore-password').value,'');
});
