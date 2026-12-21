const {test}=require("node:test");
const assert=require("node:assert/strict");
const fs=require("node:fs"),vm=require("node:vm");
async function page(role="admin"){
 const elements=new Map(),events={},calls=[];
 const element=()=>({value:"",checked:false,disabled:false,textContent:"",innerHTML:"",children:[],classList:{toggle(){},contains(){return false;}},append(value){this.children.push(value);}});
 const el=id=>{if(!elements.has(id))elements.set(id,element());return elements.get(id);};
 const view={repository:"https://github.com/Cormier-Solutions-LLC/pbsgui",current_version:"core.19",server_time:"2026-12-17T03:00:00-06:00[America/Chicago]",checked_at:0,can_install:true,downloaded:true,installing:false,available:{tag:"v0.4.0-cormier-core.20"},message:"Ready",settings:{enabled:true,check_interval_minutes:360,include_prereleases:true,auto_download:false,auto_install:false,install_window_minutes:120,schedule:{type:"daily",hour:3,minute:0}}};
 const context=vm.createContext({console,Date,document:{hidden:false,getElementById:el,createElement:element},window:{addEventListener:(name,handler)=>events[name]=handler,pbsgui:{user:{role},ready:Promise.resolve(),invoke:async(name,args)=>{calls.push({name,args:structuredClone(args)});return structuredClone(view);}}},setInterval:handler=>events.poll=handler});
 vm.runInContext(fs.readFileSync(require.resolve("../updates.js"),"utf8"),context);events.DOMContentLoaded();await new Promise(done=>setImmediate(done));
 return {el,calls,events,view,flush:()=>new Promise(done=>setImmediate(done))};
}
test("update settings save selected weekdays and automatically include download prerequisites",async()=>{
 const app=await page();app.el("updates-schedule").value="weekly";app.el("updates-day-1").checked=true;app.el("updates-day-3").checked=true;
 app.el("updates-install").checked=true;app.el("updates-install").onchange();assert.equal(app.el("updates-download").checked,true);
 app.el("updates-form").onsubmit({preventDefault(){}});await app.flush();const call=app.calls.at(-1);
 assert.equal(call.name,"save_update_settings");assert.deepEqual(call.args.settings.schedule,{type:"weekly",days:[1,3],hour:3,minute:0});assert.equal(call.args.settings.auto_install,true);assert.equal(call.args.settings.auto_download,true);
});
test("monthly ordinal schedules retain last Monday and server-local time",async()=>{
 const app=await page();app.el("updates-schedule").value="monthly_weekday";app.el("updates-week").value="-1";app.el("updates-weekday").value="1";app.el("updates-time").value="02:45";
 app.el("updates-form").onsubmit({preventDefault(){}});await app.flush();assert.deepEqual(app.calls.at(-1).args.settings.schedule,{type:"monthly_weekday",week:-1,weekday:1,hour:2,minute:45});assert.match(app.el("updates-local-time").textContent,/America\/Chicago/);
});
test("manual update controls call typed requests and status polling preserves edited settings",async()=>{
 const app=await page();app.el("updates-interval").value="15";app.events.poll();await app.flush();assert.equal(app.el("updates-interval").value,"15");
 await app.el("updates-check").onclick();assert.equal(app.calls.at(-1).name,"check_updates");await app.el("updates-download-now").onclick();assert.equal(app.calls.at(-1).name,"download_update");await app.el("updates-install-now").onclick();assert.equal(app.calls.at(-1).name,"install_update");
 app.view.can_install=false;app.events.poll();await app.flush();assert.equal(app.el("updates-install-now").disabled,true);
});
test("update administration is not loaded for non-admin users",async()=>{
 const app=await page("config");assert.equal(app.calls.length,0);
});
