CREATE PROCEDURE dbo.pbsgui_v12_state @database sysname
AS
BEGIN
 SET NOCOUNT ON;
 IF ISNULL(HAS_PERMS_BY_NAME(@database, 'DATABASE', 'BACKUP DATABASE'),0) <> 1
   THROW 51001, 'Backup permission is required on the selected database.', 1;
 SELECT d.name, d.recovery_model_desc, d.state_desc, CAST(d.is_read_only AS int) AS read_only,
   CAST(CASE WHEN d.replica_id IS NULL THEN 0 ELSE 1 END AS int) AS in_ag,
   rs.role_desc,
   CAST(sys.fn_hadr_backup_is_preferred_replica(d.name) AS int) AS preferred,
   CAST(ISNULL(ag.basic_features,0) AS int) AS basic,
   CAST(ISNULL(HAS_PERMS_BY_NAME(@database,'DATABASE','BACKUP LOG'),0) AS int) AS can_log,
   gs.primary_replica,
   CONVERT(nvarchar(36),drs.recovery_fork_guid) AS recovery_fork,
   CAST(SERVERPROPERTY('ServerName') AS nvarchar(128)) AS server_name,
   CAST(CONNECTIONPROPERTY('local_tcp_port') AS int) AS tcp_port
 FROM sys.databases d
 LEFT JOIN sys.database_recovery_status drs ON drs.database_id=d.database_id
 LEFT JOIN sys.dm_hadr_availability_replica_states rs ON rs.replica_id=d.replica_id AND rs.is_local=1
 LEFT JOIN sys.availability_replicas ar ON ar.replica_id=d.replica_id
 LEFT JOIN sys.availability_groups ag ON ag.group_id=ar.group_id
 LEFT JOIN sys.dm_hadr_availability_group_states gs ON gs.group_id=ag.group_id
 WHERE d.name=@database;
END
