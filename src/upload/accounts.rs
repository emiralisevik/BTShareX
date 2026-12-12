use super::*;
use eframe::egui;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct S3Account {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub path_style: bool,
    pub prefix: String,
    pub public_url: String,
}
impl Default for S3Account {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            region: "us-east-1".into(),
            bucket: String::new(),
            access_key: String::new(),
            secret_key: String::new(),
            path_style: false,
            prefix: String::new(),
            public_url: String::new(),
        }
    }
}
fn field(ui: &mut egui::Ui, label: &str, value: &mut String, secret: bool) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::TextEdit::singleline(value).password(secret));
    });
}
fn s3_ui(ui: &mut egui::Ui, s: &mut S3Account) {
    field(ui, "Endpoint", &mut s.endpoint, false);
    field(ui, "Region", &mut s.region, false);
    field(ui, "Bucket", &mut s.bucket, false);
    field(ui, "Access key ID", &mut s.access_key, false);
    field(ui, "Secret access key", &mut s.secret_key, true);
    ui.checkbox(&mut s.path_style, "Use path-style URLs");
    field(ui, "Object prefix pattern", &mut s.prefix, false);
    field(ui, "Public base URL", &mut s.public_url, false);
}
// Keep the stored field names, defaults, help and editor controls together.
macro_rules! accounts {
    ($( $service:literal, $help:literal => {$( $key:ident: ($label:literal,$default:literal,$secret:literal)),*}; )*)=>{
        #[derive(Clone,Debug,Serialize,Deserialize)]
        #[serde(default)]
        pub struct Accounts {
            pub s3:S3Account,pub gcs:S3Account,pub gist_public:bool,pub drive_public:bool,
            $($(pub $key:String,)*)*
        }
        impl Default for Accounts {
            fn default()->Self{Self{s3:S3Account::default(),gcs:S3Account{endpoint:"https://storage.googleapis.com".into(),region:"auto".into(),path_style:true,..Default::default()},gist_public:false,drive_public:false,$($($key:$default.into(),)*)*}}
        }
        pub fn accounts_ui(ui:&mut egui::Ui,accounts:&mut Accounts){
            ui.collapsing("Amazon S3",|ui|{ui.label("Use AWS credentials or an S3-compatible endpoint. The public base URL should serve the bucket root. Prefixes support ShareX file name patterns.");s3_ui(ui,&mut accounts.s3)});
            ui.collapsing("Google Cloud Storage",|ui|{ui.label("Use a Cloud Storage interoperability HMAC access key and secret.");s3_ui(ui,&mut accounts.gcs)});
            $(ui.collapsing($service,|ui|{
                ui.label($help);$(field(ui,$label,&mut accounts.$key,$secret);)*
                match $service{
                    "GitHub Gist"=>{ui.checkbox(&mut accounts.gist_public,"Create public gists");}
                    "Google Drive"=>{ui.checkbox(&mut accounts.drive_public,"Allow anyone with the link to read");}
                    _=>{}
                }
            });)*
        }
    };
}
accounts! {
    "Imgur","Use an OAuth access token for your account or a client ID for anonymous uploads." => {imgur_id:("Client ID","",false),imgur_token:("Access token","",true)};
    "Chevereto","Enter the full upload API endpoint and API key from your image host." => {chevereto_url:("Upload endpoint","",false),chevereto_key:("API key","",true)};
    "Pastebin","Use a developer key. Add a user key to save pastes to your account." => {pastebin_dev:("Developer key","",true),pastebin_user:("User key","",true)};
    "GitHub Gist","Use a token with permission to create gists. Secret gists are accessible by link." => {gist_token:("Access token","",true)};
    "Paste.ee","Enter your Paste.ee application key." => {pasteee_key:("API key","",true)};
    "Azure Blob Storage","The SAS must grant create or write access. Links use the unsigned blob URL." => {azure_account:("Storage account","",false),azure_container:("Container","",false),azure_sas:("SAS token","",true)};
    "Dropbox","Use a token with file-write and sharing permissions. The destination folder must exist." => {dropbox_token:("Access token","",true),dropbox_dir:("Folder","",false)};
    "OneDrive","Use a Microsoft Graph access token with file-write permission and an existing destination folder." => {onedrive_token:("Access token","",true),onedrive_dir:("Folder","",false)};
    "Google Drive","Use a Google Drive access token. Leave the folder ID empty for My Drive." => {drive_token:("Access token","",true),drive_folder:("Folder ID","",false)};
    "Box","Use a Box access token. Folder ID 0 selects the root folder." => {box_token:("Access token","",true),box_folder:("Folder ID","0",false)};
    "FTP","Plain FTP uses passive data connections. Set a public base URL serving the remote directory." => {ftp_host:("Host","",false),ftp_port:("Port","21",false),ftp_user:("Username","anonymous",false),ftp_pass:("Password","",true),ftp_dir:("Remote directory","",false),ftp_base:("HTTP base URL","",false)};
    "SFTP","Use Windows OpenSSH, an existing remote directory and a trusted host key. Select a key file or use your SSH agent." => {sftp_host:("Host","",false),sftp_port:("Port","22",false),sftp_user:("Username","",false),sftp_key:("Private key path","",false),sftp_dir:("Remote directory","",false),sftp_base:("HTTP base URL","",false)};
    "Shared folder","Copy files to a local or UNC folder. Optionally enter the URL serving that folder." => {shared_dir:("Folder","",false),shared_base:("HTTP base URL","",false)};
    "Pushbullet","Enter an access token and optional device identifier. An empty device sends to all devices." => {pushbullet_token:("Access token","",true),pushbullet_device:("Device ID","",false)};
    "Seafile","Enter the server root, a token, library ID and an existing folder in that library." => {seafile_url:("Server URL","",false),seafile_token:("Access token","",true),seafile_repo:("Library ID","",false),seafile_dir:("Folder","/",false)};
    "Nextcloud/ownCloud","Enter the server root, username and app password. The destination folder must exist." => {nextcloud_url:("Server URL","",false),nextcloud_user:("Username","",false),nextcloud_pass:("App password","",true),nextcloud_dir:("Folder","",false)};
    "Plik","Enter your Plik server root. Set an upload token if the server requires one." => {plik_url:("Server URL","",false),plik_token:("Upload token","",true)};
    "Streamable","Use the email address and password for your Streamable account." => {streamable_user:("Email","",false),streamable_pass:("Password","",true)};
    "Send to email","Compose a message in the default mail app. To send a file link, choose a configured file host." => {email_dest:("File host name","",false),email_recipient:("Recipient","",false)};
    "Bitly","Enter a Bitly access token." => {bitly_token:("Access token","",true)};
    "Polr","Enter the full v2 shorten endpoint and an optional API key." => {polr_url:("Shorten endpoint","",false),polr_key:("API key","",true)};
    "YOURLS","Enter the full yourls-api.php endpoint and signature token." => {yourls_url:("API endpoint","",false),yourls_key:("Signature","",true)};
    "Kutt","Enter the server root and an API key from your Kutt account." => {kutt_url:("Server URL","https://kutt.it",false),kutt_key:("API key","",true)};
    "Zero width","Use a zws-compatible API to register the invisible short code. Set the public base URL if the API returns only a code." => {zero_api:("API endpoint","https://api.zws.im",false),zero_base:("Public base URL","https://zws.im",false),zero_token:("Bearer token","",true)};
}
