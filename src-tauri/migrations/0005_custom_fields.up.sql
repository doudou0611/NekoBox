-- User-defined metadata. Field keys, definition IDs and option IDs are stable
-- identities; display names are editable labels and never participate in joins.
CREATE TABLE custom_field_definitions (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(trim(id)) > 0),
    key TEXT NOT NULL UNIQUE CHECK (
        length(key) = 38
        AND substr(key, 1, 6) = 'field_'
        AND substr(key, 7) NOT GLOB '*[^0-9a-f]*'
    ),
    name TEXT NOT NULL CHECK (
        length(trim(name)) > 0
        AND name = trim(name)
        AND instr(name, char(0)) = 0
    ),
    value_type TEXT NOT NULL CHECK (
        value_type IN (
            'text',
            'number',
            'boolean',
            'date',
            'single_select',
            'multi_select'
        )
    ),
    options_json TEXT NOT NULL DEFAULT '[]' CHECK (
        json_valid(options_json)
        AND json_type(options_json) = 'array'
        AND (
            (
                value_type IN ('text', 'number', 'boolean', 'date')
                AND json_array_length(options_json) = 0
            )
            OR (
                value_type IN ('single_select', 'multi_select')
                AND json_array_length(options_json) > 0
            )
        )
    ),
    sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (
        created_at GLOB '????-??-??T??:??:??*Z'
        AND julianday(created_at) IS NOT NULL
    ),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (
        updated_at GLOB '????-??-??T??:??:??*Z'
        AND julianday(updated_at) IS NOT NULL
    )
) STRICT;

CREATE TABLE game_custom_field_values (
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    definition_id TEXT NOT NULL REFERENCES custom_field_definitions(id) ON DELETE CASCADE,
    value_json TEXT NOT NULL CHECK (json_valid(value_json)),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (
        created_at GLOB '????-??-??T??:??:??*Z'
        AND julianday(created_at) IS NOT NULL
    ),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (
        updated_at GLOB '????-??-??T??:??:??*Z'
        AND julianday(updated_at) IS NOT NULL
    ),
    PRIMARY KEY (game_id, definition_id)
) STRICT;

CREATE INDEX custom_field_definitions_sort_idx
ON custom_field_definitions(sort_order, id);

CREATE INDEX game_custom_field_values_definition_idx
ON game_custom_field_values(definition_id, game_id);
