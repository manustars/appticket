# The heading under which docs/deploy.md and docs/compose.md register each add-on, which the
# add-ons' READMEs link, sourced by scripts/guide-addons.sh and scripts/test-compose.sh.

# addon_heading NAME: the heading's text for the add-on NAME (assistant, zabbix or meshcentral);
# fails for another name.
addon_heading() {
  case $1 in
    assistant) echo "The Assistant" ;;
    zabbix) echo "The Zabbix add-on" ;;
    meshcentral) echo "The MeshCentral add-on" ;;
    *) return 1 ;;
  esac
}

# addon_anchor NAME: the anchor of that heading, as GitHub makes it (the-zabbix-add-on).
addon_anchor() {
  addon_heading "$1" | tr 'A-Z ' 'a-z-'
}
