// Links a MeshCentral account to device groups with the right Device Details (0x100000) and no
// other, as the MeshCentral add-on's account needs: `meshctrl AddUserToDeviceGroup` cannot grant
// that right without full rights. It sends MeshCentral's own `addmeshuser` command over its
// control channel, signed in as an administrator of the groups, and verifies TLS: against Node's
// public roots, or, when MC_CA names a file, against the certificates in it alone, such as
// meshcentral-data/root-cert-public.crt.
//
//   MC_URL=wss://meshcentral.example.com/ MC_USER=admin MC_PASSWORD=… \
//   NODE_PATH=<MeshCentral's folder>/node_modules node grant-device-details.js \
//     user//hd-addon 'mesh//<group id>' ['mesh//<group id>' …]
//
// NODE_PATH lets Node find the `ws` module that MeshCentral installs. It prints MeshCentral's
// answer for each group and exits with an error when one of them was not linked.
const fs = require('fs');
const WebSocket = require('ws');

const DEVICE_DETAILS = 0x100000;
const [account, ...groups] = process.argv.slice(2);
const { MC_URL, MC_USER, MC_PASSWORD, MC_CA } = process.env;
if (!account || groups.length === 0 || !MC_URL || !MC_USER || !MC_PASSWORD) {
  console.error('usage: MC_URL=wss://<server>/ MC_USER=<admin> MC_PASSWORD=<password> ' +
    'node grant-device-details.js user//<account> mesh//<group id> ...');
  process.exit(2);
}
const b64 = (s) => Buffer.from(s).toString('base64');
const ws = new WebSocket(MC_URL.replace(/\/?$/, '/') + 'control.ashx', {
  headers: { 'x-meshauth': b64(MC_USER) + ',' + b64(MC_PASSWORD) },
  ca: MC_CA ? [fs.readFileSync(MC_CA)] : undefined,
});
let pending = groups.length;
let failed = false;
const timer = setTimeout(() => { console.error('MeshCentral did not answer'); process.exit(1); }, 30000);
ws.on('message', (data) => {
  const m = JSON.parse(data.toString());
  if (m.action === 'close') { console.error('refused: ' + m.cause + ' ' + (m.msg || '')); process.exit(1); }
  if (m.action === 'userinfo') {
    groups.forEach((meshid, i) => ws.send(JSON.stringify({
      action: 'addmeshuser', meshid, userids: [account], meshadmin: DEVICE_DETAILS,
      responseid: String(i),
    })));
  }
  if (m.action === 'addmeshuser') {
    const meshid = groups[Number(m.responseid)];
    console.log(meshid + ': ' + m.result);
    if (m.success !== 1) { failed = true; }
    if (--pending === 0) { clearTimeout(timer); ws.close(); }
  }
});
ws.on('close', () => process.exit(failed || pending > 0 ? 1 : 0));
ws.on('error', (e) => { console.error(String(e)); process.exit(1); });
