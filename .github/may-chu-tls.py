"""Đứng trước máy chủ RTMP giả lập để thử RTMPS: nhận TLS ở cổng 14430, chuyển tiếp tới cổng 19350."""
import socket
import ssl
import threading

context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain("c.pem", "k.pem")
listener = socket.create_server(("127.0.0.1", 14430))
outside = context.wrap_socket(listener.accept()[0], server_side=True)
inside = socket.create_connection(("127.0.0.1", 19350))


def copy(source, target):
    try:
        while data := source.recv(65536):
            target.sendall(data)
    except OSError:
        pass
    inside.close()


threading.Thread(target=copy, args=(inside, outside), daemon=True).start()
copy(outside, inside)
