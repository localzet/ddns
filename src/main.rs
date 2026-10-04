use systray::Application;
use ssh2::Session;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::thread;
use serde::Deserialize;
use std::fs;
use rfd::MessageDialog;
use rfd::MessageLevel;

#[derive(Deserialize)]
struct Config {
    connection: ConnectionConfig,
}

#[derive(Deserialize)]
struct ConnectionConfig {
    server_address: String,
    username: String,
    password: String,
    local_port: u16,
    remote_port: u16,
}

#[derive(Clone)]
struct AppState {
    is_connected: Arc<Mutex<bool>>,
}

fn build_menu(app: &Arc<Mutex<Application>>, app_state: &AppState) {
    let app_clone = Arc::clone(app);
    let app_state_clone = app_state.clone();
    app.lock().unwrap().add_menu_item("Connect", move |_| {
        let app_state = app_state_clone.clone();
        let app_handle = Arc::clone(&app_clone);
        thread::spawn(move || {
            let config: Config = toml::from_str(&fs::read_to_string("config.toml").unwrap()).unwrap();
            if let Err(e) = establish_connection(&config, &app_state, &app_handle) {
                show_error("Failed to connect", &e.to_string());
            }
        });
        Ok::<_, systray::Error>(())
    }).unwrap();

    let app_clone = Arc::clone(app);
    let app_state_clone = app_state.clone();
    app.lock().unwrap().add_menu_item("Disconnect", move |_| {
        {
            let mut is_connected = app_state_clone.is_connected.lock().unwrap();
            *is_connected = false;
        }
        set_icon(&app_clone, "disconnected");
        println!("SSH tunnel disconnected");
        Ok::<_, systray::Error>(())
    }).unwrap();

    app.lock().unwrap().add_menu_item("Quit", move |window| {
        window.quit();
        println!("Quit clicked!");
        std::process::exit(0);
        Ok::<_, systray::Error>(())
    }).unwrap();
}

fn set_icon(app: &Arc<Mutex<Application>>, name: &str) {
    let icon_path = match name {
        "connected" => "icons/connected.ico",
        _ => "icons/disconnected.ico",
    };
    println!("Attempting to set icon: {}", icon_path);

    // Проверка существования файла иконки
    if !std::path::Path::new(icon_path).exists() {
        show_error("Icon file not found", &format!("The file {} does not exist", icon_path));
        return;
    }

    if let Err(e) = app.lock().unwrap().set_icon_from_file(icon_path) {
        show_error("Failed to set icon", &e.to_string());
    } else {
        println!("Icon set successfully: {}", icon_path);
    }
}

fn show_error(title: &str, message: &str) {
    MessageDialog::new()
        .set_level(MessageLevel::Error)
        .set_title(title)
        .set_description(message)
        .show();
}

fn establish_connection(config: &Config, app_state: &AppState, app: &Arc<Mutex<Application>>) -> Result<(), Box<dyn std::error::Error>> {
    println!("Attempting to connect to SSH server at {}", config.connection.server_address);

    // Разрешим адрес сервера в сокетные адреса для диагностики
    match config.connection.server_address.to_socket_addrs() {
        Ok(addrs) => {
            for addr in addrs {
                println!("Resolved address: {}", addr);
            }
        },
        Err(e) => {
            show_error("Failed to resolve server address", &e.to_string());
            return Err(Box::new(e));
        }
    }

    let tcp = match TcpStream::connect(&config.connection.server_address) {
        Ok(tcp) => tcp,
        Err(e) => {
            show_error("Failed to connect to server", &e.to_string());
            return Err(Box::new(e));
        }
    };

    println!("TCP connection established");

    let mut session = Session::new()?;
    session.set_tcp_stream(tcp);
    session.handshake()?;
    println!("SSH handshake completed");

    match session.userauth_password(&config.connection.username, &config.connection.password) {
        Ok(_) => println!("Authentication successful"),
        Err(e) => {
            show_error("Authentication failed", &e.to_string());
            return Err(Box::new(e));
        }
    };

    if session.authenticated() {
        println!("Session authenticated");

        // Установление прямого TCP-канала с дополнительной диагностикой
        match session.channel_direct_tcpip("127.0.0.1", config.connection.local_port, Some((&config.connection.server_address, config.connection.remote_port))) {
            Ok(mut channel) => {
                println!("SSH channel established successfully");
                match channel.send_eof() {
                    Ok(_) => println!("EOF sent successfully"),
                    Err(e) => {
                        show_error("Failed to send EOF", &e.to_string());
                        return Err(Box::new(e));
                    }
                }
                {
                    println!("Updating connection status...");
                    let mut is_connected = app_state.is_connected.lock().unwrap();
                    *is_connected = true;
                    println!("Connection status updated");
                }
                println!("Setting icon to 'connected'");
                // set_icon(app, "connected");
                println!("SSH tunnel established from 127.0.0.1:{} to remote port {}", config.connection.local_port, config.connection.remote_port);
            },
            Err(e) => {
                show_error("Failed to establish SSH channel", &e.to_string());
                return Err(Box::new(e));
            }
        }

        // Проверка состояния туннеля
        if let Ok(mut channel) = session.channel_session() {
            println!("Verifying tunnel connection...");
            if let Err(e) = channel.exec("echo Tunnel is working") {
                show_error("Failed to verify tunnel connection", &e.to_string());
                return Err(Box::new(e));
            } else {
                println!("Tunnel connection verified");
            }
        } else {
            show_error("Failed to create verification channel", "Could not create session channel for verification");
            return Err(Box::new("Could not create session channel for verification").into());
        }
    } else {
        show_error("Authentication failed", "Invalid username or password");
    }

    Ok(())
}

fn main() {
    let app_state = AppState {
        is_connected: Arc::new(Mutex::new(false)),
    };

    let app = Arc::new(Mutex::new(Application::new().expect("Couldn't create a new systray application")));
    set_icon(&app, "disconnected");
    build_menu(&app, &app_state);

    app.lock().unwrap().wait_for_message().unwrap();
}
