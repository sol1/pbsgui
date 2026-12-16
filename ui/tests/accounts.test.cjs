const {test}=require("node:test"),assert=require("node:assert/strict"),fs=require("node:fs"),vm=require("node:vm");
test("initial key unlock keeps application requests blocked until master credentials are created",async()=>{
 const handlers={},elements=new Map(),calls=[];
 const el=id=>{if(!elements.has(id))elements.set(id,{classList:{add(){},remove(){},toggle(){}},focus(){},value:""});return elements.get(id);};
 const context={Response,TextDecoder,Event,window:{addEventListener:(e,h)=>handlers[e]=h,dispatchEvent(){}},document:{getElementById:el,body:{classList:{add(){},remove(){}}}},fetch:async(url,options={})=>{
  calls.push({url,options});
  if(url==="/api/session"&&!options.method)return new Response('{"authenticated":false,"initialized":false}');
  if(url==="/api/session"){const value=JSON.parse(options.body);return new Response(JSON.stringify(value.action==="unlock"?{authenticated:false,initialized:false}:{authenticated:true,user:{username:"master",role:"admin"}}));}
  return new Response('{"reply":"jobs","jobs":[]}\n');
 }};
 vm.runInNewContext(fs.readFileSync(require.resolve("../transport.js"),"utf8"),context);await handlers.DOMContentLoaded();
 let complete=false;const pending=context.window.pbsgui.invoke("list_jobs").then(()=>complete=true);await new Promise(resolve=>setImmediate(resolve));assert.equal(complete,false);assert.equal(calls.length,1);
 el("web-key").value="initial-key";await el("web-login-form").onsubmit({preventDefault(){}});assert.equal(complete,false);assert.equal(calls.length,2);assert.equal(JSON.parse(calls[1].options.body).action,"unlock");
 el("app-username").value="master";el("app-login-password").value="master fixture password";el("app-confirm-password").value="master fixture password";await el("web-login-form").onsubmit({preventDefault(){}});await pending;
 assert.equal(JSON.parse(calls[2].options.body).action,"bootstrap");assert.equal(calls[3].url,"/api/request");assert.equal(el("app-login-password").value,"");assert.equal(el("web-key").value,"");
});
