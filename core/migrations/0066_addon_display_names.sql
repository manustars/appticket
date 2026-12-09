-- An add-on gives the name of its system as it is written, such as "MeshCentral", which agents read
-- wherever the add-on is named (sdk/README.md, "Display name"); its registered name stays the
-- identifier of commands, configuration and the API. None until the add-on gives one, as for an
-- add-on of an earlier version: agents then read the registered name. A core of the previous
-- version does not read the column.
ALTER TABLE addons
    ADD COLUMN display_name text
        CHECK (char_length(display_name) BETWEEN 1 AND 50 AND display_name = btrim(display_name));
