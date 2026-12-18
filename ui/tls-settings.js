// Persistent machine-wide outbound TLS certificate policy.
(()=>{
  "use strict";
  window.pbsgui.ignoreCertificateErrors=false;
  window.addEventListener("DOMContentLoaded",()=>{
    const panel=document.createElement("div");panel.className="settings-panel hidden";
    panel.innerHTML=`<h2>Outbound TLS certificates</h2><form id="tls-policy-form"><label><input id="tls-policy-ignore" type="checkbox"> Ignore TLS certificate errors globally</label><p>Applies to SQL, PBS, Proxmox and outbound relay connections on this installation. Traffic remains encrypted, but certificates and saved fingerprints are not verified. Disabled by default.</p><button type="submit">Save certificate setting</button></form><p id="tls-policy-status" role="status"></p>`;
    document.getElementById("settings-view").append(panel);
    const field=document.getElementById("tls-policy-ignore"),status=document.getElementById("tls-policy-status");
    function apply(value){window.pbsgui.ignoreCertificateErrors=value.ignore_certificate_errors===true;field.checked=window.pbsgui.ignoreCertificateErrors;if(typeof renderSqlCertificate==="function")renderSqlCertificate();if(typeof updatePbsControls==="function")updatePbsControls();window.dispatchEvent(new Event("pbsgui-tls-settings"));}
    async function load(){panel.classList.toggle("hidden",window.pbsgui.user?.role!=="admin");try{apply(await window.pbsgui.invoke("get_tls_settings"));}catch(error){status.textContent=String(error);}}
    document.getElementById("tls-policy-form").onsubmit=async event=>{event.preventDefault();try{apply(await window.pbsgui.invoke("save_tls_settings",{ignoreCertificateErrors:field.checked}));status.textContent="Saved permanently. Applies to new outbound connections immediately.";}catch(error){status.textContent=String(error);}};
    window.pbsgui.ready.then(load);window.addEventListener("pbsgui-signed-in",load);
  });
})();
