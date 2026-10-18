# PotatoDBMapper exact ID mappings

Source: https://github.com/GoldenPotato137/PotatoDBMapper

Derived from the vn_mapper.db bundled in PotatoVN commit abce4ec4.
Input SHA-256: be361c2611199ac7e29af563d6c9bc951f6ea72faf919ad629d3b431d1a83e96

Columns: VndbId, BgmId, YmgalId, SteamId (tab-separated). Zero means absent.
Only positive external IDs with mapping similarity exactly 1.0 are retained.
Titles and fuzzy mappings are excluded. This is a static fallback, not a live mirror.

License: Apache-2.0; see ../../licenses/PotatoDBMapper-Apache-2.0.txt.
