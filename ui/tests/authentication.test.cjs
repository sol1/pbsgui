const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');const vm=require('node:vm');
async function page({search='',stored=null,replies=[],protocol='https:'}={}){
 const handlers={},elements=new Map(),calls=[],historyCalls=[],storage=new Map(stored?[['pbsgui-oidc',JSON.stringify(stored)]]:[]);
 const element=id=>{if(!elements.has(id))elements.set(id,{value:'',textContent:'',classList:{add(){},remove(){},toggle(){}},focus(){},replaceChildren(){},append(child){if(id==='app-realm'&&!this.value)this.value=child.value;}});return elements.get(id);};
 const context={Response,TextDecoder,URLSearchParams,Date,console,location:{protocol,origin:`${protocol}//app.example:8079`,pathname:'/',search,assign(url){this.assigned=url;}},history:{replaceState(...args){historyCalls.push(args);}},sessionStorage:{getItem:k=>storage.get(k),removeItem:k=>storage.delete(k),setItem:(k,v)=>storage.set(k,v)},window:{addEventListener:(n,f)=>handlers[n]=f,dispatchEvent(){}},document:{getElementById:element,createElement:()=>({}),body:{classList:{add(){},remove(){}}}},fetch:async(url,options)=>{calls.push({url,options});assert.ok(replies.length,'Unexpected network request');return new Response(JSON.stringify(replies.shift()));}};
 vm.runInNewContext(fs.readFileSync(require.resolve('../transport.js'),'utf8'),context);await handlers.DOMContentLoaded();return {context,element,calls,historyCalls,storage};
}
test('OpenID callback rejects unbound state before redeeming a code and removes query credentials',async()=>{
 const p=await page({search:'?state=attacker&code=secret-code',stored:{state:'expected',redirect_url:'https://app.example:8079',created:Date.now()}});
 assert.equal(p.calls.length,0);assert.equal(p.storage.size,0);assert.equal(p.historyCalls[0][2],'/');assert.match(p.element('web-login-error').textContent,/state is missing or expired/);
});
test('OpenID callback redeems only its matching, unexpired browser flow',async()=>{
 const p=await page({search:'?state=expected&code=one-use-code',stored:{state:'expected',redirect_url:'https://app.example:8079',created:Date.now()},replies:[{authenticated:true,user:{username:'user@oidc',role:'read_only'}},{authenticated:true,user:{username:'user@oidc',role:'read_only'}}]});
 const sent=JSON.parse(p.calls[0].options.body);assert.equal(sent.action,'openid_finish');assert.equal(sent.code,'one-use-code');assert.equal(p.calls[0].url,'/api/session');assert.equal(p.storage.size,0);assert.equal(p.context.window.pbsgui.user.username,'user@oidc');
});
test('MFA challenge does not unlock the application and the second request sends only the response',async()=>{
 const p=await page({replies:[{authenticated:false,initialized:true,provider:{enabled:true,realms:[{realm:'pam',type:'pam'}]}},{authenticated:false,provider:{mfa_required:true,challenge:'signed-challenge'}},{authenticated:true,user:{username:'operator@pam',role:'config'}}]});
 p.element('app-username').value='operator';p.element('app-login-password').value='first-password';await p.element('web-login-form').onsubmit({preventDefault(){}});
 assert.equal(p.context.window.pbsgui.user,null);assert.equal(p.element('app-login-password').value,'');
 p.element('app-login-password').value='totp:123456';await p.element('web-login-form').onsubmit({preventDefault(){}});
 const second=JSON.parse(p.calls[2].options.body);assert.equal(second.challenge,'signed-challenge');assert.equal(second.password,'totp:123456');assert.equal(second.username,'operator@pam');assert.equal(p.context.window.pbsgui.user.role,'config');
});
test('HTTP page sends neither Proxmox sign-in nor root enrollment credentials',async()=>{
 const p=await page({protocol:'http:',replies:[{authenticated:false,initialized:true,provider:{enabled:true,realms:[{realm:'pam',type:'pam'}]}}]});
 p.element('app-username').value='operator';p.element('app-login-password').value='do-not-send';await p.element('web-login-form').onsubmit({preventDefault(){}});
 assert.equal(p.calls.length,1);assert.match(p.element('web-login-error').textContent,/requires HTTPS/);assert.equal(p.element('app-login-password').value,'');
 await assert.rejects(p.context.window.pbsgui.invoke('join_proxmox',{password:'do-not-send'}),/requires HTTPS/);assert.equal(p.calls.length,1);
});
test('local administrator selection uses local password authentication while Proxmox is configured',async()=>{
 const p=await page({replies:[{authenticated:false,initialized:true,provider:{enabled:true,realms:[{realm:'pam',type:'pam'}]}},{authenticated:true,user:{username:'master',role:'admin'}}]});
 p.element('app-realm').value='';p.element('app-username').value='master';p.element('app-login-password').value='local fixture password';
 await p.element('web-login-form').onsubmit({preventDefault(){}});
 const request=JSON.parse(p.calls[1].options.body);assert.equal(request.action,'login');assert.equal(request.username,'master');assert.equal(p.context.window.pbsgui.user.role,'admin');
});
test('configuration recovery passwords are blocked before HTTP transmission',async()=>{
 const p=await page({protocol:'http:',replies:[{authenticated:false,initialized:true}]});
 for(const command of ['backup_configuration','inspect_configuration_backup','restore_configuration','save_configuration_job'])await assert.rejects(p.context.window.pbsgui.invoke(command,{password:'do-not-transmit'}),/require HTTPS/);
 assert.equal(p.calls.length,1);
});
