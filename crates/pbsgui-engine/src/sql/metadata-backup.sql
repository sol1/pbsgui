CREATE PROCEDURE dbo.pbsgui_v12_backup @database sysname, @operation nvarchar(128), @device nvarchar(260)
AS
BEGIN
 SET NOCOUNT ON;
 IF ISNULL(HAS_PERMS_BY_NAME(@database, 'DATABASE', 'BACKUP DATABASE'),0) <> 1
   THROW 51001, 'Backup permission is required on the selected database.', 1;
 IF @operation NOT LIKE N'PBSGui/%' OR LEN(@operation)<>43
   THROW 51002, 'Invalid PBSGui operation identifier.', 1;
 DECLARE @id int;
 SELECT @id=MAX(bs.backup_set_id)
 FROM msdb.dbo.backupset bs
 JOIN msdb.dbo.backupmediafamily mf ON mf.media_set_id=bs.media_set_id
 WHERE bs.database_name=@database AND bs.name=@operation AND mf.physical_device_name=@device
   AND bs.backup_finish_date IS NOT NULL AND bs.type IN ('D','L') AND bs.is_damaged=0;
 IF (SELECT COUNT(*) FROM msdb.dbo.backupset bs
     JOIN msdb.dbo.backupmediafamily mf ON mf.media_set_id=bs.media_set_id
     WHERE bs.database_name=@database AND bs.name=@operation AND mf.physical_device_name=@device
       AND bs.backup_finish_date IS NOT NULL AND bs.type IN ('D','L') AND bs.is_damaged=0) > 1
   THROW 51003, 'Ambiguous backup operation metadata.', 1;
 SELECT CONVERT(varchar(40),first_lsn) AS first_lsn, CONVERT(varchar(40),last_lsn) AS last_lsn,
   CONVERT(varchar(40),database_backup_lsn) AS db_backup_lsn, [type] AS btype,
   DATEDIFF_BIG(SECOND,'1970-01-01',backup_finish_date) - CASE WHEN time_zone BETWEEN -48 AND 48 THEN CAST(time_zone AS int)*15*60 ELSE DATEDIFF(MINUTE,GETUTCDATE(),GETDATE())*60 END AS finish_unix,
   CONVERT(nvarchar(36),last_recovery_fork_guid) AS recovery_fork,
   CONVERT(nvarchar(36),family_guid) AS family_guid, CAST(is_copy_only AS int) AS copy_only
 FROM msdb.dbo.backupset WHERE backup_set_id=@id;
 SELECT logical_name,physical_name,file_type FROM msdb.dbo.backupfile WHERE backup_set_id=@id ORDER BY file_number;
 SELECT COUNT(*) AS active_operations FROM sys.dm_exec_sessions s
 JOIN sys.dm_exec_requests r ON r.session_id=s.session_id
 WHERE SUBSTRING(s.context_info,1,DATALENGTH(CONVERT(varbinary(128),@operation)))=CONVERT(varbinary(128),@operation) AND r.command LIKE 'BACKUP%';
END
