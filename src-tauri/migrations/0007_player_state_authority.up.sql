-- Personal state is authoritative. Legacy game columns are output projections;
-- old backup/import inputs must be adapted explicitly at their boundary.
DROP TRIGGER games_player_projection_after_update;

CREATE TRIGGER player_state_projection_after_insert
AFTER INSERT ON game_player_state
BEGIN
    UPDATE games SET status=NEW.status,is_favorite=NEW.is_favorite,
        is_hidden=NEW.is_hidden,user_rating=NEW.user_rating
    WHERE id=NEW.game_id;
END;

CREATE TRIGGER player_state_projection_after_update
AFTER UPDATE OF status,is_favorite,is_hidden,user_rating ON game_player_state
BEGIN
    UPDATE games SET status=NEW.status,is_favorite=NEW.is_favorite,
        is_hidden=NEW.is_hidden,user_rating=NEW.user_rating
    WHERE id=NEW.game_id;
END;

CREATE TRIGGER player_state_projection_after_delete
AFTER DELETE ON game_player_state
BEGIN
    UPDATE games SET status='not_started',is_favorite=0,is_hidden=0,user_rating=NULL
    WHERE id=OLD.game_id;
END;

-- Repair existing drift using only the authoritative state (missing = defaults).
UPDATE games SET
    status=COALESCE((SELECT status FROM game_player_state WHERE game_id=games.id),'not_started'),
    is_favorite=COALESCE((SELECT is_favorite FROM game_player_state WHERE game_id=games.id),0),
    is_hidden=COALESCE((SELECT is_hidden FROM game_player_state WHERE game_id=games.id),0),
    user_rating=(SELECT user_rating FROM game_player_state WHERE game_id=games.id);
