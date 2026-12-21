// Application updates are owned by the engine and continue while the UI is closed.
(()=>{
  "use strict";
  const el=id=>document.getElementById(id),invoke=(...args)=>window.pbsgui.invoke(...args);
  let view=null,busy=false;
  window.addEventListener("DOMContentLoaded",()=>{
    const panel=document.createElement("div");panel.id="updates-panel";panel.className="settings-panel hidden";
    const weekdays=[[1,"Monday"],[2,"Tuesday"],[3,"Wednesday"],[4,"Thursday"],[5,"Friday"],[6,"Saturday"],[0,"Sunday"]];
    panel.innerHTML=`<h2>Application updates</h2>
      <p>Source: <a href="https://github.com/Cormier-Solutions-LLC/pbsgui/releases" target="_blank" rel="noopener">Cormier-Solutions-LLC/pbsgui releases</a></p>
      <p id="updates-version"></p><p id="updates-local-time"></p>
      <form id="updates-form">
        <label><input id="updates-enabled" type="checkbox"> Check for updates automatically</label>
        <label>Check every (minutes)<input id="updates-interval" type="number" min="15" max="10080" value="360" required></label>
        <label>Release channel<select id="updates-channel"><option value="all">Stable and Cormier prereleases</option><option value="stable">Stable releases only</option></select></label>
        <label><input id="updates-download" type="checkbox"> Download updates automatically</label>
        <label><input id="updates-install" type="checkbox"> Install updates automatically during the schedule below</label>
        <label>Install on<select id="updates-schedule"><option value="daily">Every day</option><option value="weekly">Selected weekdays</option><option value="monthly">Day of the month</option><option value="monthly_weekday">A weekday of the month</option></select></label>
        <div id="updates-days">${weekdays.map(([day,name])=>`<label><input id="updates-day-${day}" type="checkbox" value="${day}"> ${name}</label>`).join("")}</div>
        <label id="updates-month-day-label">Day of month<input id="updates-month-day" type="number" min="1" max="31" value="1"></label>
        <div id="updates-month-weekday"><label>Occurrence<select id="updates-week"><option value="1">First</option><option value="2">Second</option><option value="3">Third</option><option value="4">Fourth</option><option value="-1">Last</option></select></label><label>Weekday<select id="updates-weekday">${weekdays.map(([day,name])=>`<option value="${day}">${name}</option>`).join("")}</select></label></div>
        <label>Installation time (server local time)<input id="updates-time" type="time" value="03:00" required></label>
        <label>Installation window (minutes)<input id="updates-window" type="number" min="15" max="1440" value="120" required></label>
        <p>Installation waits for backups, restores and pending SQL uploads. Close desktop and console windows; the web interface reconnects after services restart. The existing interfaces and configuration are retained. A day beyond the end of a month uses that month's last day.</p>
        <button id="updates-save" type="submit">Save update settings</button>
      </form>
      <p id="updates-support"></p>
      <div class="actions"><button id="updates-check" type="button">Check now</button><button id="updates-download-now" type="button">Download update</button><button id="updates-install-now" type="button">Install now (restart services)</button></div>
      <p id="updates-status" role="status" aria-live="polite"></p>`;
    el("settings-view").append(panel);
    function scheduleFields(){const kind=el("updates-schedule").value;el("updates-days").classList.toggle("hidden",kind!=="weekly");el("updates-month-day-label").classList.toggle("hidden",kind!=="monthly");el("updates-month-weekday").classList.toggle("hidden",kind!=="monthly_weekday");}
    function buttons(){for(const id of ["updates-save","updates-check"])el(id).disabled=busy||!!view?.installing;el("updates-download-now").disabled=busy||!view?.available||!!view?.installing;el("updates-install-now").disabled=busy||!view?.downloaded||!view?.can_install||!!view?.installing;el("updates-install").disabled=!view?.can_install;}
    function display(value,fill){view=value;el("updates-version").textContent=`Installed: ${value.current_version}. ${value.available?`Available: ${value.available.tag}.`:""} Last checked: ${value.checked_at?new Date(value.checked_at*1000).toLocaleString():"never"}.`;el("updates-local-time").textContent=`Server clock: ${value.server_time}`;el("updates-support").textContent=value.installation_note||"";el("updates-status").textContent=value.message||"Automatic checks run in the background while the engine service is running.";
      if(fill){const s=value.settings;el("updates-enabled").checked=s.enabled;el("updates-interval").value=s.check_interval_minutes;el("updates-channel").value=s.include_prereleases?"all":"stable";el("updates-download").checked=s.auto_download;el("updates-install").checked=s.auto_install;el("updates-window").value=s.install_window_minutes;el("updates-schedule").value=s.schedule.type;el("updates-time").value=`${String(s.schedule.hour).padStart(2,"0")}:${String(s.schedule.minute).padStart(2,"0")}`;for(const [day]of weekdays)el(`updates-day-${day}`).checked=(s.schedule.days||[]).includes(day);el("updates-month-day").value=s.schedule.day||1;el("updates-week").value=s.schedule.week||1;el("updates-weekday").value=s.schedule.weekday??1;scheduleFields();}buttons();}
    async function load(fill=true){panel.classList.toggle("hidden",window.pbsgui.user?.role!=="admin");if(window.pbsgui.user?.role!=="admin")return;try{display(await invoke("get_updates"),fill);}catch(error){el("updates-status").textContent=String(error);}}
    async function work(command,args){busy=true;buttons();try{display(await invoke(command,args),false);}catch(error){el("updates-status").textContent=String(error);}finally{busy=false;buttons();}}
    el("updates-schedule").onchange=scheduleFields;
    el("updates-install").onchange=()=>{if(el("updates-install").checked){el("updates-enabled").checked=true;el("updates-download").checked=true;}};
    el("updates-form").onsubmit=event=>{event.preventDefault();const [hour,minute]=el("updates-time").value.split(":").map(Number);const schedule={type:el("updates-schedule").value,hour,minute};if(schedule.type==="weekly")schedule.days=weekdays.filter(([day])=>el(`updates-day-${day}`).checked).map(([day])=>day);if(schedule.type==="monthly")schedule.day=Number(el("updates-month-day").value);if(schedule.type==="monthly_weekday"){schedule.week=Number(el("updates-week").value);schedule.weekday=Number(el("updates-weekday").value);}work("save_update_settings",{settings:{enabled:el("updates-enabled").checked,check_interval_minutes:Number(el("updates-interval").value),include_prereleases:el("updates-channel").value==="all",auto_download:el("updates-download").checked,auto_install:el("updates-install").checked,schedule,install_window_minutes:Number(el("updates-window").value)}});};
    el("updates-check").onclick=()=>work("check_updates");el("updates-download-now").onclick=()=>work("download_update");el("updates-install-now").onclick=()=>work("install_update");
    window.pbsgui.ready.then(()=>load());window.addEventListener("pbsgui-signed-in",()=>load());
    setInterval(()=>{if(!document.hidden&&!el("settings-view").classList.contains("hidden"))load(false);},15000);
    scheduleFields();
  });
})();
