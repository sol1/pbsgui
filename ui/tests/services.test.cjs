const {test}=require("node:test"),assert=require("node:assert/strict"),fs=require("node:fs"),vm=require("node:vm");
function fixture(role="admin",protocol="https:",responses={}){
 class Element{
  constructor(tag="div"){this.tagName=tag;this.children=[];this.value="";this.checked=false;this.textContent="";this.hidden=new Set();this.classList={add:v=>this.hidden.add(v),remove:v=>this.hidden.delete(v),toggle:(v,on)=>on?this.hidden.add(v):this.hidden.delete(v)};}
  append(...items){this.children.push(...items);} replaceChildren(...items){this.children=items;this.textContent="";} focus(){} remove(){}
  querySelectorAll(){return this.children.flatMap(c=>c.children||[]).filter(c=>c.tagName==="input"&&c.checked);}
 }
 const elements=new Map(),events={},calls=[],blobs=[];
 const el=id=>{if(!elements.has(id))elements.set(id,new Element());return elements.get(id);};
 const setup={bind:"0.0.0.0",port:8317,listening:true,build:"0.4.0-cormier-core.12 (fixture)",agents:[{name:"db01",host:"DB01",version:"fixture",connected:true,managed:true}]};
 const config={staging_root:"C:\\PBSGuiSqlStaging",sql_services:[{name:"MSSQLSERVER",account:"DOMAIN\\sqlsvc"}],writer_identities:[]};
 const context={Blob,URL:{createObjectURL:b=>{blobs.push(b);return "blob:private-fixture";},revokeObjectURL(){}},location:{protocol,hostname:"manager"},document:{getElementById:el,createElement:t=>new Element(t),createTextNode:text=>({textContent:text}),body:new Element()},window:{addEventListener:(e,h)=>events[e]=h,confirm:()=>true,pbsgui:{web:true,user:{username:"fixture",role},invoke:async(command,args)=>{calls.push({command,args});return responses[command]?responses[command](args):command==="get_backup_service_setup"?setup:command==="get_backup_service_config"?config:{enrollment:{agent_name:"db01",token:"PRIVATE-FIXTURE-TOKEN"},setup};}}}};
 vm.runInNewContext(fs.readFileSync(require.resolve("../services.js"),"utf8"),context);
 return {context,el,calls,blobs,setup,config,events};
}
test("service enrollment requires Admin, HTTPS and explicit confirmation before requesting credentials",async()=>{
 for(const [role,protocol,confirmed] of [["config","https:",true],["admin","http:",true],["admin","https:",false]]){
  const f=fixture(role,protocol);f.el("services-confirm").checked=confirmed;
  await f.el("services-enroll").onsubmit({preventDefault(){}});
  assert.equal(f.calls.length,0);assert.equal(f.blobs.length,0);assert.ok(f.el("services-status").textContent);
 }
});
test("enrollment produces a private download without exposing the credential in status or registration rows",async()=>{
 const f=fixture();f.el("services-confirm").checked=true;f.el("services-name").value="db01";f.el("services-address").value="manager:8317";
 await f.el("services-enroll").onsubmit({preventDefault(){}});
 assert.equal(f.calls[0].command,"enroll_backup_service");assert.equal(f.calls[0].args.confirmed,true);
 assert.equal(f.blobs.length,1);assert.match(await f.blobs[0].text(),/PRIVATE-FIXTURE-TOKEN/);
 assert.doesNotMatch(f.el("services-status").textContent,/PRIVATE-FIXTURE-TOKEN/);
 assert.equal(f.el("services-download").children[0].download,"db01-enrollment.json");
 assert.match(f.el("services-installer").href,/pbsgui-service_0\.4\.0-cormier-core\.12_x64-setup\.exe$/);
});
test("read-only can view service identities while Config saves only selected discovered writers",async()=>{
 for(const role of ["read_only","config"]){
  const f=fixture(role);await f.context.window.BackupServices.load();
  await f.el("services-list").children[0].children[1].onclick();
  const check=f.el("service-config-writers").children[0].children[0];check.checked=true;
  assert.equal(check.disabled,role==="read_only");
  await f.el("service-config").onsubmit({preventDefault(){}});
  const sent=f.calls.filter(c=>c.command==="configure_backup_service");
  assert.equal(sent.length,role==="config"?1:0);
  if(sent.length)assert.equal(JSON.stringify(sent[0].args),JSON.stringify({name:"db01",writerIdentities:["DOMAIN\\sqlsvc"]}));
 }
});
test("a changed sign-in cannot receive a late enrollment download",async()=>{
 let finish;const f=fixture("admin","https:",{enroll_backup_service:()=>new Promise(resolve=>finish=resolve)});
 f.el("services-confirm").checked=true;
 const pending=f.el("services-enroll").onsubmit({preventDefault(){}});
 f.context.window.pbsgui.user={role:"read_only"};f.events["pbsgui-signed-in"]();
 finish({enrollment:{agent_name:"db01",token:"PRIVATE-FIXTURE-TOKEN"},setup:f.setup});await pending;
 assert.equal(f.blobs.length,0);
});
