// Copyright 2023 RobustMQ Team
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use paho_mqtt::Message;

#[derive(Debug, Clone, Default)]
pub struct ClientTestProperties {
    pub(crate) mqtt_version: u32,
    pub(crate) client_id: String,
    pub(crate) addr: String,
    pub(crate) ws: bool,
    pub(crate) ssl: bool,
    pub(crate) request_response: bool,
    pub(crate) user_name: String,
    pub(crate) password: String,
    pub(crate) will: Option<Message>,
    pub(crate) err_pwd: bool,
    pub(crate) conn_is_err: bool,
    pub(crate) packet_size: Option<u32>,
}

pub mod acl_test;
pub mod advertiser_test;
pub mod blacklist_test;
pub mod clean_session_test;
pub mod client_id_test;
pub mod common;
pub mod connect_test;
pub mod connector_test;
pub mod content_type_test;
pub mod delay_publish_test;
pub mod keep_alive_test;
pub mod lastwill_message_test;
pub mod login_test;
pub mod message_expire_test;
pub mod network_test;
pub mod packet_size_test;
pub mod payload_format_test;
pub mod properties_test;
pub mod protocol_version_test;
pub mod qos_test;
pub mod req_resp_test;
pub mod request_problem_info_test;
pub mod retain_message_test;
pub mod schema_test;
pub mod session_expire_test;
pub mod share_sub_test;
pub mod sub_auto_test;
pub mod sub_exclusive_test;
pub mod sub_identifier_test;
pub mod sub_opt_no_local_test;
pub mod sub_opt_retain_as_publish_test;
pub mod sub_opt_retain_handling_test;
pub mod sub_wildcards_test;
pub mod tenant;
pub mod topic_alias_test;
pub mod topic_delete_test;
pub mod topic_rewrite_emqx_examples_test;
pub mod topic_rewrite_test;
pub mod user_properties_test;
pub mod user_test;

// todo
pub mod connect_authentication_test;
mod flapping_detect_test;
mod quic_server;
