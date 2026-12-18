CREATE PROCEDURE dbo.pbsgui_v12_topology @database sysname
AS
BEGIN
 SET NOCOUNT ON;
 IF ISNULL(HAS_PERMS_BY_NAME(@database, 'DATABASE', 'BACKUP DATABASE'),0) <> 1
   THROW 51001, 'Backup permission is required on the selected database.', 1;
 SELECT DISTINCT ar.replica_server_name, l.dns_name AS listener_name, l.port AS listener_port
 FROM sys.databases d
 JOIN sys.availability_replicas local_replica ON local_replica.replica_id=d.replica_id
 JOIN sys.availability_replicas ar ON ar.group_id=local_replica.group_id
 LEFT JOIN sys.availability_group_listeners l ON l.group_id=local_replica.group_id
 WHERE d.name=@database;
END
