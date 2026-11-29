# An add-on leaves alone what it no longer sees

An add-on that supplies assets retires one when it is gone from a part of its system the add-on
still sees: a device deleted, or moved out of every name a customer's external references cover.
When a name that an external reference of an active customer covers is no longer visible to the
add-on at all, the add-on retires nothing under it. A device group in MeshCentral vanishes from
the add-on's view in the same way whether it was deleted or the add-on's account lost its link to
it, and the add-on cannot tell which. Instead it reports a conflict saying that the name is no
longer visible, and that if the group was deleted its external reference should be removed. It
leaves the assets it supplied under that name as they are until no external reference covers the
name, and then retires them like any other asset that left its system.

Retiring an asset takes its holder away, and supplying it again does not give the holder back. A
permission removed by mistake on the other system would otherwise wipe the holders of a whole
customer, and an agent would have to set them again one by one. Renaming a group behaves better
too. The old name stops being visible and is reported, and the new name is uncovered until an
agent picks it. The add-on then supplies the same assets under it, with the same references,
holders included.

The add-on keeps no record of the name each asset came from, and a reference such as a
MeshCentral device's names no group. So while any covered name of a customer is not visible, the
add-on retires none of that customer's assets, but still supplies and updates the ones it sees. A
device deleted from another group of the same customer meanwhile is retired only once the conflict
is settled. That delay happens only while a conflict is on show, and it costs less than
remembering each asset's name across restarts.

The MeshCentral add-on is the first to follow this rule. The Zabbix add-on, written before it,
still retires everything it no longer finds, and is brought in line separately.

## Considered options

- **Retire whatever is no longer found, as the Zabbix add-on first did.** This is simple and keeps
  the catalog exact after a deletion, but a lost permission and a deletion look the same, and the
  first costs every holder.
- **Retire after the name has been invisible for some days.** A deletion would clean up by itself,
  but a permission problem noticed late would still cost the holders, and the delay would be one
  more setting to explain.
- **Only log it.** No asset would be lost, but nobody reads an add-on's log until something is
  already wrong, and the assets of a deleted group would stay active for good with nobody told.
