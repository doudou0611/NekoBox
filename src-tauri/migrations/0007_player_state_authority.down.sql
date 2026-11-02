DROP TRIGGER player_state_projection_after_insert;
DROP TRIGGER player_state_projection_after_update;
DROP TRIGGER player_state_projection_after_delete;

CREATE TRIGGER games_player_projection_after_update
AFTER UPDATE OF status,is_favorite,is_hidden,user_rating ON games
BEGIN
    UPDATE game_player_state
    SET status=NEW.status,is_favorite=NEW.is_favorite,is_hidden=NEW.is_hidden,
        user_rating=NEW.user_rating,updated_at=NEW.updated_at
    WHERE game_id=NEW.id;
END;
