# The devices with an agent of the test MeshCentral, which a test cannot add while the server
# runs: compose.yaml's meshcentral-accounts appends them to the database once, server stopped, with
# --dbexport, this program and --dbimport (docs/research/meshcentral.md, section 6, route 2). The
# device group "Seeded MeshAgent devices" is the administrator's, who links each test's account to
# it; its devices have the system info their agents would have sent, such as serial numbers and
# hardware UUIDs, but new-05, whose agent has not sent it yet, first connected at
# 2026-01-01T00:00:00Z. No device is ever online. The tests know the ids, serial numbers and UUIDs
# below (addons/meshcentral/tests). The records it adds replace those of the same ids, so that a
# database seeded by an earlier version of this program can be seeded again.
def mesh: "mesh//qQnu1xn1hE7oFEnPqAj3$DMleyxofXMu9iKo3tdUYrYfnKp3OSAkxH5wr3iCiqw4";
def admin: "user//admin";
def all_rights: 4294967295;
# 2026-01-01T00:00:00Z, in milliseconds.
def first_connect: 1767225600000;
def device($id; $name; $agent; $osdesc; $connected):
  {_id: $id, type: "node", domain: "", meshid: mesh, mtype: 2, icon: 1, name: $name,
   rname: $name, osdesc: $osdesc, agent: {ver: 0, id: $agent, caps: 15},
   firstconnect: $connected};
def sysinfo($id; $hardware):
  {_id: ("si" + $id), type: "sysinfo", domain: "", hash: ("seeded-" + $id),
   time: first_connect, hardware: $hardware};
def node($n): "node//" + $n;
(node("joIzLHIni5wwQ5YJ2Sv4SlYeFcXvr8C26ZWNDceifstyHxQoWmL3@hRqeYXmkhC9")) as $web
| (node("HKGLv6080wBsd3HaydaPML5Oo4CV5$xjmZncIPVmHJ8U6qkin71BbLK@J8$P5UiA")) as $ws
| (node("$wvqsmyoP@TLDdZtw59Gm6CA2NJYadZR5IJWi2hDEYJieJTXNyAC9i$0iE0Q81DI")) as $mac
| (node("pVDGhKnrb7DOorgtYbpMh0pcjqFAh0$VIOLmpZQATWz43lUgDhVxGVZWzQFp8KSy")) as $nas
| (node("s@NvIEqqNI65ERERhsfExwMnyGuvoj3koA40nzZbNBTubU3ggFgQK3W@3OHRJ1gJ")) as $new
| (first_connect - 86400000) as $yesterday
| [
  {_id: mesh, type: "mesh", domain: "", mtype: 2, name: "Seeded MeshAgent devices", desc: "",
   links: {(admin): {name: "admin", rights: all_rights}}},
  device($web; "web-01"; 6; "Debian GNU/Linux 12 (bookworm)"; $yesterday),
  sysinfo($web; {identifiers: {bios_serial: "HD-SEED-0001", board_serial: "HD-BOARD-0001",
                               product_uuid: "3f6b1d2e-8a47-4c95-b0e3-5d18a7c4e926"}}),
  device($ws; "ws-02"; 4; "Microsoft Windows 11 Pro - 23H2/22631"; $yesterday),
  sysinfo($ws; {identifiers: {chassis_serial: "To be filled by O.E.M.",
                              bios_serial: "HD-SEED-0002", board_serial: "HD-BOARD-0002",
                              product_uuid: "A7C2E5F1-4B38-4D6A-9E17-C8F03B2D6A54"}}),
  device($mac; "mac-03"; 16; "macOS 14 Sonoma"; $yesterday),
  sysinfo($mac; {identifiers: {board_serial: "HD-SEED-0003"}}),
  device($nas; "nas-04"; 6; "Ubuntu 24.04 LTS"; $yesterday),
  sysinfo($nas; {identifiers: {bios_serial: "0000000000", board_serial: "HD-BOARD-0004",
                               product_uuid: "03000200-0400-0500-0006-000700080009"},
                 linux: {chassis_serial: "HD-SEED-0004"}}),
  device($new; "new-05"; 6; "Debian GNU/Linux 12 (bookworm)"; first_connect)
] as $seeded
| map(select(._id | IN($seeded[]._id) | not))
| map(if ._id == admin then .links[mesh] = {rights: all_rights} else . end)
+ $seeded
