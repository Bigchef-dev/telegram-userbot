-- Vérifications lecture seule sur une COPIE de data/telegram.db
-- Usage : cp ../data/telegram.db /tmp/poc-telegram.db
--         sqlite3 /tmp/poc-telegram.db < scripts/poc/db-check.sql

SELECT 'legacy_scheduled_rows' AS check_name,
       COUNT(*) AS value
FROM deliveries
WHERE external_message_id IS NOT NULL
   OR mode = 'SCHEDULED';

SELECT 'tables' AS check_name, group_concat(name, ',') AS value
FROM (
  SELECT name FROM sqlite_master
  WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
  ORDER BY name
);

SELECT 'poll_steps_with_entities' AS check_name,
       COUNT(*) AS value
FROM workflow_steps
WHERE config_payload LIKE '%"entities"%';

-- Exemple d'inspection des entités stockées (lecture seule) :
-- SELECT id, substr(config_payload, 1, 400) FROM workflow_steps LIMIT 5;
