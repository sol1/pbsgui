const {test}=require("node:test");
const assert=require("node:assert/strict");
const fs=require("node:fs"),vm=require("node:vm");
function page(handler=async()=>({}),https=true,native=false){
 const elements=new Map(),calls=[];
 function element(){return {value:"",checked:false,disabled:false,children:[],classList:{toggle(){},add(){},remove(){}},append(...children){this.children.push(...children);},prepend(child){this.children.unshift(child);},replaceChildren(...children){this.children=children;},insertBefore(child){this.children.push(child);},addEventListener(){}};}
 const el=id=>{if(!elements.has(id))elements.set(id,element());return elements.get(id);};
 const context=vm.createContext({console,structuredClone,location:{protocol:https?"https:":"http:"},Option:function(text,value){return {text,value};},window:{...(native?{__TAURI__:{core:{}}}:{}),pbsgui:{invoke:async(name,args)=>{calls.push({name,args:structuredClone(args)});return handler(name,args);}}},document:{getElementById:el,createElement:element,createTextNode:text=>({text})},gatherSqlConnForm:()=>({connection:{id:"single-profile",name:"SQL",server:"DB01",port:1433,auth:{kind:"integrated"},...context.window.SqlNative.fields()}}),openSqlConnForm:connection=>context.window.SqlNative.open(connection),loadSqlConnections:async()=>{}});
 vm.runInContext(fs.readFileSync(require.resolve("../sql-native.js"),"utf8"),context);
 const connection={id:"single-profile",server:"DB01",replicas:[],staging:{sql_path:"\\\\DB01\\PBSGuiSqlStaging$",read_path:"C:\\PBSGuiSqlStaging",databases:["Orders"],writer_identities:["DOMAIN\\DB02$"],log_backups:true,follow_primary:true}};
 context.window.SqlNative.open(connection);
 el("sqln-login").value="pbsBackupUser";el("sqln-runtime").value="sql_login";el("sqln-admin-kind").value=native?"integrated":"sql_login";el("sqln-admin-user").value="temporary-admin";el("sqln-admin-pass").value="temporary-credential";
 return {el,calls,context,connection,output:()=>el("sqln-output").textContent};
}
test("browser provisioning refuses HTTP before sending temporary credentials",async()=>{
 const app=page(undefined,false);await app.el("sqln-preview").onclick();assert.equal(app.calls.length,0);assert.match(app.output(),/Enable TLS/);
});
test("invoking desktop identity is distinct from engine integrated backup identity",async()=>{
 const app=page(async()=>({can_apply:false,unreviewed_replicas:[],available_databases:["Orders"],identity:"DOMAIN\\InvokingUser"}),true,true);
 await app.el("sqln-load").onclick();assert.equal(app.calls[0].args.provision.auth.kind,"integrated");assert.equal(app.calls[0].args.provision.password,null);assert.match(app.output(),/InvokingUser/);
});
test("scoped setup requires preview and explicit confirmation, preserves one profile and clears passwords",async()=>{
 let applied;
 const app=page(async(name,args)=>{
  if(name==="sql_provision_preview")return {can_apply:true,preview_token:"reviewed",unreviewed_replicas:[]};
  if(name==="sql_provision_apply"){applied=args;return {connection:app.connection,message:"created"};}
 });
 await app.el("sqln-apply").onclick();assert.equal(applied,undefined);
 await app.el("sqln-preview").onclick();assert.equal(app.el("sqln-apply").disabled,true);
 app.el("sqln-confirm").checked=true;app.el("sqln-confirm").onchange();assert.equal(app.el("sqln-apply").disabled,false);
 await app.el("sqln-apply").onclick();assert.equal(applied.confirmed,true);assert.equal(applied.previewToken,"reviewed");assert.equal(applied.plan.connection.id,"single-profile");assert.deepEqual(Array.from(applied.plan.databases),["Orders"]);assert.equal(app.el("sqln-admin-pass").value,"");assert.equal(app.el("sqln-runtime-pass").value,"");assert.equal(app.output(),"created");
});
test("unreviewed replicas stay inside one connection and block apply",async()=>{
 const app=page(async()=>({can_apply:false,unreviewed_replicas:[{server:"DB02",port:1433,trust_server_certificate:null}]}));
 await app.el("sqln-preview").onclick();assert.equal(app.context.window.SqlNative.fields().replicas.length,1);assert.equal(app.context.window.SqlNative.fields().replicas[0].server,"DB02");
 app.el("sqln-confirm").checked=true;app.el("sqln-confirm").onchange();assert.equal(app.el("sqln-apply").disabled,true);await app.el("sqln-apply").onclick();assert.equal(app.calls.filter(c=>c.name==="sql_provision_apply").length,0);
});
test("failed credential creation clears temporary password fields",async()=>{
 const app=page(async(name)=>{if(name==="sql_provision_preview")return {can_apply:true,preview_token:"review",unreviewed_replicas:[]};throw new Error("Partial result; inspect newly created users");});
 await app.el("sqln-preview").onclick();app.el("sqln-confirm").checked=true;await app.el("sqln-apply").onclick();assert.equal(app.el("sqln-admin-pass").value,"");assert.match(app.output(),/Partial result/);
});
test("saved staging and pending-upload checks retain exact IDs and database scope",async()=>{
 const app=page(async()=>[]);await app.el("sqln-readiness").onclick();await app.el("sqln-pending").onclick();assert.equal(app.calls[0].args.connectionId,"single-profile");assert.deepEqual(Array.from(app.calls[0].args.databases),["Orders"]);assert.equal(app.calls[1].name,"list_sql_pending");
});
