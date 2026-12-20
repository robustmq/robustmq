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

use crate::common::channel::RequestChannel;
use crate::common::connection_manager::ConnectionManager;
use crate::common::tool::{check_connection_limit, read_packet, send_protocol_error_frame};
use crate::protocol::nats::send_nats_info;
use broker_core::cache::NodeCacheManager;
use common_base::error::common::CommonError;
use common_base::error::ResultCommonError;
use common_base::task::TaskSupervisor;
use common_config::broker::broker_config;
use common_metrics::mqtt::packets::record_received_error_metrics;
use futures_util::StreamExt;
use metadata_struct::connection::{NetworkConnection, NetworkConnectionType};
use protocol::codec::{RobustMQCodec, RobustMQCodecWrapper};
use protocol::robust::{RobustMQPacket, RobustMQProtocol};
use rate_limit::global::GlobalRateLimiterManager;
use rustls_pemfile::{certs, private_key};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::Path;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::select;
use tokio::sync::mpsc::Receiver;
use tokio::sync::{broadcast, mpsc};
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;
use tokio_util::codec::{FramedRead, FramedWrite};
use tracing::{debug, error};

pub struct TlsAcceptorContext {
    pub accept_thread_num: usize,
    pub listener: Arc<TcpListener>,
    pub stop_sx: broadcast::Sender<bool>,
    pub network_type: NetworkConnectionType,
    pub protocol: RobustMQProtocol,
    pub connection_manager: Arc<ConnectionManager>,
    pub broker_cache: Arc<NodeCacheManager>,
    pub request_channel: Arc<RequestChannel>,
    pub global_limit_manager: Arc<GlobalRateLimiterManager>,
    pub codec: RobustMQCodec,
    pub task_supervisor: Arc<TaskSupervisor>,
}

pub(crate) fn load_certs(path: &Path) -> io::Result<Vec<CertificateDer<'static>>> {
    certs(&mut BufReader::new(File::open(path)?)).collect()
}

pub(crate) fn load_key(path: &Path) -> io::Result<PrivateKeyDer<'static>> {
    private_key(&mut BufReader::new(File::open(path)?))
        .unwrap()
        .ok_or(io::Error::other("no private key found".to_string()))
}

pub async fn acceptor_tls_process(ctx: TlsAcceptorContext) -> ResultCommonError {
    let tls_acceptor = create_tls_accept()?;
    let listen_port = ctx
        .listener
        .local_addr()
        .map(|a| a.port() as u32)
        .unwrap_or(0);

    for index in 1..=ctx.accept_thread_num {
        let listener = ctx.listener.clone();
        let connection_manager = ctx.connection_manager.clone();
        let mut stop_rx = ctx.stop_sx.subscribe();
        let request_channel = ctx.request_channel.clone();
        let raw_tls_acceptor = tls_acceptor.clone();
        let network_type = ctx.network_type.clone();
        let protocol = ctx.protocol.clone();
        let row_codec = ctx.codec.clone();
        let row_broker_cache = ctx.broker_cache.clone();
        let row_global_limit_manager = ctx.global_limit_manager.clone();
        let task_name = format!(
            "{:?}-{}-tls-acceptor-{}",
            ctx.protocol, ctx.network_type, index
        );
        ctx.task_supervisor.spawn(task_name, async move {
            debug!(
                "{} Server acceptor thread {} start successfully.",
                network_type, index
            );
            loop {
                select! {
                    val = stop_rx.recv() =>{
                        match val {
                            Ok(true) => {
                                debug!("{} Server acceptor thread {} stopped successfully.", network_type, index);
                                break;
                            }
                            Ok(false) => {}
                            Err(broadcast::error::RecvError::Closed) => {
                                debug!(
                                    "{} Server acceptor thread {} stop channel closed, exiting.",
                                    network_type, index
                                );
                                break;
                            }
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                debug!(
                                    "{} Server acceptor thread {} lagged on stop channel, skipped {} messages.",
                                    network_type, index, skipped
                                );
                            }
                        }
                    }
                    val = listener.accept()=>{
                        match val{
                            Ok((stream, addr)) => {
                                debug!("Accept {} tls connection:{:?}", network_type, addr);
                                let stream = match raw_tls_acceptor.accept(stream).await{
                                    Ok(da) => da,
                                    Err(e) => {
                                        error!("{} Accepter failed to read Stream with error message :{e:?}", network_type);
                                        continue;
                                    }
                                };

                                let (r_stream, w_stream) = tokio::io::split(stream);
                                let read_frame_stream = FramedRead::new(r_stream, row_codec.clone());
                                let write_frame_stream = FramedWrite::new(w_stream, row_codec.clone());

                                if check_connection_limit(&row_global_limit_manager, &row_broker_cache, &connection_manager, &addr).await{
                                    continue;
                                }

                                let (connection_stop_sx, connection_stop_rx) = mpsc::channel::<bool>(1);
                                let connection = NetworkConnection::new(
                                    NetworkConnectionType::Tls,
                                    addr,
                                    Some(connection_stop_sx.clone())
                                )
                                .with_listen_port(listen_port);
                                connection_manager.add_connection(connection.clone());
                                connection_manager.add_tcp_tls_write(connection.connection_id, write_frame_stream);

                                if protocol.is_nats() {
                                    send_nats_info(&row_broker_cache, connection.connection_id, &connection_manager,&network_type, &addr).await;
                                }

                                read_tls_frame_process(row_broker_cache.clone(), connection_manager.clone(),read_frame_stream, connection, request_channel.clone(), connection_stop_rx, network_type.clone(), protocol.clone());
                            }
                            Err(e) => {
                                error!("{} accept failed to create connection with error message :{:?}", network_type, e);
                            }
                        }
                    }
                };
            }
        });
    }
    Ok(())
}

// spawn connection read thread
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_tls_frame_process(
    broker_cache: Arc<NodeCacheManager>,
    connection_manager: Arc<ConnectionManager>,
    mut read_frame_stream: FramedRead<
        tokio::io::ReadHalf<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
        RobustMQCodec,
    >,
    connection: NetworkConnection,
    request_channel: Arc<RequestChannel>,
    mut connection_stop_rx: Receiver<bool>,
    network_type: NetworkConnectionType,
    protocol: RobustMQProtocol,
) {
    tokio::spawn(Box::pin(async move {
        loop {
            select! {
                val = connection_stop_rx.recv() =>{
                    match val {
                        Some(true) => {
                            debug!("{} connection 【{}】 acceptor thread stopped successfully.",network_type, connection.connection_id);
                            break;
                        }
                        Some(false) => {}
                        None => {
                            debug!(
                                "{} connection 【{}】 stop channel closed, exiting read loop.",
                                network_type, connection.connection_id
                            );
                            break;
                        }
                    }
                }
                package = read_frame_stream.next()=>{
                    if let Some(pkg) = package {
                        match pkg {
                            Ok(pack) => {
                                if broker_cache.is_stop().await{
                                    debug!("{} connection 【{}】 acceptor thread stopped successfully.",network_type, connection.connection_id);
                                    break;
                                }
                                debug!("recv packet:{:?}",pack);
                                 match pack{
                                    RobustMQCodecWrapper::MQTT(pk) =>{
                                        read_packet(RobustMQPacket::MQTT(pk.packet), &request_channel, &connection, &network_type).await;
                                    }
                                    RobustMQCodecWrapper::KAFKA(pk) => {
                                        read_packet(RobustMQPacket::KAFKA(pk), &request_channel, &connection, &network_type).await;
                                    }
                                    RobustMQCodecWrapper::AMQP(pk) => {
                                        read_packet(RobustMQPacket::AMQP(vec![pk]), &request_channel, &connection, &network_type).await;
                                    }
                                     RobustMQCodecWrapper::StorageEngine(pk) => {
                                        read_packet(RobustMQPacket::StorageEngine(pk), &request_channel, &connection, &network_type).await;
                                    }
                                    RobustMQCodecWrapper::NATS(pkt) => {
                                        read_packet(RobustMQPacket::NATS(pkt), &request_channel, &connection, &network_type).await;
                                    }
                                }
                            }
                            Err(e) => {
                                record_received_error_metrics(network_type.clone());
                                debug!(
                                    "{} connection parsing packet format error message :{:?}",
                                    network_type, e
                                );
                                send_protocol_error_frame(
                                    &connection_manager,
                                    connection.connection_id,
                                    &protocol,
                                    &e,
                                )
                                .await;
                                connection_manager.mark_close_connect(connection.connection_id).await;
                                break;
                            }
                        }
                     }else{
                        debug!("Tls client disconnected (EOF): connection_id={}", connection.connection_id);
                        connection_manager.mark_close_connect(connection.connection_id).await;
                        break;
                     }
                }
            }
        }
    }));
}

#[allow(clippy::result_large_err)]
fn create_tls_accept() -> Result<TlsAcceptor, CommonError> {
    let conf = broker_config();
    let certs = load_certs(Path::new(&conf.broker_network.tls_cert))?;
    let key = load_key(Path::new(&conf.broker_network.tls_key))?;
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}
